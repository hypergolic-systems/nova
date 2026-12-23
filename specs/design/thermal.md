# Thermal

Heat on a vessel: what makes it, where it goes, radiators, and how hot an RTG grows. How rules are written and kept: [`README.md`](README.md). Where a cryocooler's heat comes from is in [`tanks.md`](tanks.md) (TANK-13, TANK-14, TANK-52); an RTG's heat in [`power.md`](power.md) (POW-67); an ion engine's in [`engines.md`](engines.md) (ENG-18).

Units: heat flows are watts (W), heat held is joules (J), temperatures are degrees Celsius (°C), thermal mass is joules per kelvin (J/K).

This spec names no part. Each radiator's and RTG's figures are in its part definition (`specs/part-data.md`). Examples use hypothetical parts.

## 1. The heat bus

**THERM-1.** Each vessel has one heat bus. The parts that make heat put it on the bus; the vessel's radiators take it off. The bus holds nothing: what goes on it is, at every moment, what the radiators take, so a heat source runs only as far as there is radiator capacity for its heat. What the bus has to share out is therefore room for heat, which is called *cold* here: heat sources use it, radiators provide it. Radiators provide it only as heat sources ask for it, and no power source runs only to give a radiator something to reject.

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

**THERM-3.** A fixed radiator is always out. A folding one starts a flight folded and rejects nothing until it is extended; the player extends and retracts it in flight, and it keeps rejecting until it has folded. Extending and retracting take the length of its animation.

## 3. RTG heat

**THERM-4.** An RTG's decay heat, less what becomes electricity, warms its own mass; its temperature is the heat its mass holds over its thermal mass. It sheds heat by itself in proportion to how hot it is, up to its rejection figure at its temperature limit (between its vacuum and one-atmosphere figures by pressure, as THERM-2), and passes up to its outlet limit to the vessel's heat bus. At its limit the rest of its heat is lost, and nothing worse happens.

An RTG making 1875 W of waste heat that can shed 1800 W by itself, with no radiator, warms until it sheds the 1800 W; if 1800 W is all it can shed at its limit, it reaches its limit and holds there. With a radiator that takes its last 75 W, it stays cool.
Open: does an RTG at its limit take damage?

## 4. Who is served first

**THERM-5.** An RTG sheds what it can by itself before it puts anything on the bus. On the bus, an RTG's heat and an ion engine's (ENG-18) take the radiators' capacity before anything else; cryocoolers get what is left, and one that gets less than its heat runs that much less (TANK-14). Cryocoolers also come after the avionics: they are in the second power class (POW-18), so a shortage of power never takes it from the avionics to keep a cooler running.

## 5. What there is to know

**THERM-6.** For each RTG: the heat it makes now, what it sheds by itself, what it passes to the radiators, its temperature against its limit, and how long until it reaches its limit when it is warming. For each radiator: what it rejects against its rating where the vessel is, in sunlight or shadow and in the air about it, its pump's draw, and, for a folding one, whether it is out, folded or moving. For each cryocooler: its heat, against the heat it would give at the stage it is set to. For the vessel: the heat made and the heat rejected, against what the radiators that are out could reject.
