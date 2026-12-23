# The coolant loop: ammonia, evaporators, and radiators that care where they are mounted

Design, 2026-12-22. The first of four pieces of a thermal model for Nova. Rules it changes are in `specs/design/thermal.md`, `tanks.md`, `power.md` and `ui-design.md`; those are updated in the same work.

## 1. Intent

Heat today is a bookkeeping check: one bus, radiators with a fixed rating, and almost any radiator covers almost any craft. This makes it something a player designs around and occasionally manages:

- **In the editor:** how much radiator, mounted how, and how much coolant to carry for peaks.
- **In flight:** a gauge with a time on it. Run over what the radiators reject for a while, recover later, or spend coolant for good to recover now.

It follows Nova's principles: scarcity is opt-in (a simple craft adds a radiator and is done), there are several ways to solve one problem (radiator, coolant, evaporator, less load), and it costs nothing between events for a vessel in the background.

## 2. Goals, non-goals, anti-goals

Goals:
- Coolant as a real substance in the tanks the player already configures.
- A short-term trade of heat against time, and an emergency lever that costs something permanent.
- Placement of fixed radiators matters, with no attitude to keep.
- Figures at which radiator, coolant and evaporator each win somewhere.

Non-goals, left for later pieces, in this order: reactors and the NaK (~800 K) loop; mining and ISRU; cold, heaters and loops shared by docked vessels. The ion engine itself (#46) is separate work; when it is built its heat goes on this loop as ENG-18 says. An RTG shedding in proportion to its temperature (#158) stays its own issue.

Anti-goals:
- Per-part temperatures with conduction between parts.
- Any link with aerodynamic heating (§9).
- Asking the player to hold an attitude.
- Requiring coolant before a radiator works.
- Heat destroying a vessel.

## 3. The loop

- Each vessel has one coolant loop, the present heat bus, at about 290 K. Heat sources put heat on it; radiators and evaporators take it off.
- **Coolant is optional.** Heat sources and radiators come with their lines filled, so a radiator works with no coolant aboard. The loop then holds no heat, as now (THERM-1).
- **Ammonia aboard gives the loop a heat capacity**: litres held × 113 kJ/L. All the coolant is at one temperature, so the loop has one figure, 0 % (cold) to 100 % (warm), whichever tanks the ammonia is in.
- Heat beyond what the radiators take warms the coolant at a constant rate. When there is spare radiator capacity the radiators run at full until the coolant is cold again.
- At 100 % sources are held to what is being rejected. The order: RTGs and ion engines (THERM-5); then fuel cells as far as avionics need their power; then cryocoolers; then fuel cells for everything else. So heat capacity goes first to what keeps the vessel under control. For this, coolers move to the second power class, where POW-18 has them.
- A craft launches with its coolant cold.
- When a vessel splits, each piece keeps the same percentage with the ammonia it has. Dropping a tank therefore takes its share of heat and capacity.

**In the simulation** the bus carries *cold*, the room there is for heat, instead of heat:
- a heat source consumes cold; a radiator or an evaporator produces it;
- the coolant is one store of cold on the bus, much as batteries are of charge: capacity litres × 113 kJ/L, full when the coolant is cold, empty when it is all warm;
- producers are curtailed in this order: solar panels and RTGs, fuel cells, radiators, evaporators. A radiator so re-cools the coolant with what it has spare, and an evaporator does only what the radiators leave.

This direction matters. With heat on the bus and radiators as loads, as now, the solver serves loads first and would run a fuel cell, ahead of the sun, only to give the radiators something to reject (against POW-41). As producers ranked after the cells they cannot cause that. The first thing to build is a test of this arrangement on the solver alone, with a panel, a cell, a cooler, a radiator, an evaporator and coolant; if it fails, stop and return to this section.

The coolant is one store, not two resources, cold and warm ammonia. The ammonia itself is an ordinary tank resource. The percentage is saved with the vessel.

Radiators run at their full rating whenever there is heat to take, not in proportion to how warm the coolant is: a load below the rating leaves the whole buffer free, the time to the limit is exact, and there are no extra events.

## 4. Ammonia

A new resource in `data/Resources/Nova.toml`, a storable fluid (no boil-off, no insulation), which any general-purpose tank volume can hold.

| | |
|---|---:|
| Density | 0.6 kg/L |
| Specific heat | 4700 J/kg·K |
| Swing, cold to warm | 40 K |
| Heat it holds | 113 kJ/L |
| Heat to evaporate it | 1.2 MJ/kg, 720 kJ/L |

The first four are properties of the resource, declared in its definition with units in the key names. All ammonia aboard is coolant.

100 L (60 kg) absorbs 11.3 MJ: 19 minutes of 10 kW over the radiators' capacity.

## 5. The evaporator

A small part of Nova's own that boils ammonia overboard.

- Rated 25 kW, 25 kg. It draws no power. At its rating it spends 0.035 L/s.
- The player switches it on and off. It never switches itself on, and launches off.
- While on it takes what heat the radiators do not, up to its rating, including heat already in the coolant. With the coolant cold and the radiators coping it spends nothing.
- The ammonia it spends comes from all the vessel's coolant tanks in proportion to what they hold. Boiled coolant is gone, with its mass and its heat capacity. With none left it does nothing.
- Its vapour gives no thrust. It works at any ambient pressure.

Dumping warm liquid is useless: it removes heat and capacity in proportion. Evaporating is not, because the heat of evaporation comes from what stays: from fully warm, boiling 13.6 % of the coolant brings the rest to cold (0.864 × 113 = 0.136 × 720, the boiled part carrying its own warmth away).

**In the simulation** it is the last producer of cold (§3). The loop's capacity is held constant between steps. A step is 1 % of the vessel's ammonia tank capacity evaporated (or the last of it): at a step the spent coolant comes off the capacity and the level together, so the percentage does not jump. Tank contents and mass are reported as continuous ramps. The solver's core does not change.

Its part has a stand-in model, a stock model borrowed as the Payload's `PART` config does, until one is made.

## 6. Radiators

### 6.1 Sunlight and the one attitude

POW-11 takes the vessel to be held at the best attitude for its panels. It becomes the best attitude for **panels and radiators together**, one attitude for both:

> Of the sampled directions of the sun, the one with the greatest product of *(what the panels give ÷ their ratings)* × *(what the radiators reject ÷ their ratings)*.

- Only panels making power and radiators that are out count. With no such panels, or no such radiators, that factor is 1.
- A **flat fixed radiator** (`radPanelSm`, `radPanelLg`) rejects from its outward face. Sunlight on that face costs it `0.377 × S × cos θ` of its vacuum rating, never below nothing, where S is the sunlight against Kerbin's and θ the sun's angle to its face. (0.377 = 0.10 absorbed of 1361 W/m², over 361 W/m² radiated at 290 K with emissivity 0.9.)
- The **edge panel** (`radPanelEdge`) is a fin with two broad faces, one of which the sun can reach: sunlight costs it `0.19 × S × |cos θ|`.
- A **folding radiator** turns edge-on to the sun, so sunlight costs it nothing at any attitude. This mirrors fixed and tracking solar panels.
- In shadow sunlight costs nothing.
- S is POW-10's inverse-square sunlight, which today's server does not apply to panels either (#116). Building it for both is part of this work and its first step: panels will give more than their rating inside Kerbin's orbit and less outside it. Handed over in steps of 1 %, and the attitude is chosen again at each.
- A fixed radiator's facing is the thinnest axis of the bounding box KSP reports for it, for a flat panel pointing away from where it attaches; its definition says whether it has one face or two. Until KSP has reported it, sunlight costs it nothing (as POW-40).

A craft with no fixed radiators gets exactly the panel output it gets today. With fixed panels and fixed radiators all on one face, the worst layout:

| | Sun's angle | Panels | Radiators |
|---|---:|---:|---:|
| Kerbin (S = 1) | 0° | 100 % | 62 % |
| Moho (S = 6.7) | 78° | 20 %, of 6.7 times the sunlight | 50 % |

Mounted at right angles, both give their full share.

### 6.2 Air

The rating lies between its vacuum figure, after sunlight, and its one-atmosphere figure by ambient pressure (THERM-2). An RTG's own shedding follows pressure in the same way (THERM-4), so an RTG in Kerbin's air stays below its limit. Closes #156. Pressure is handed over in steps.

### 6.3 Figures

Folding radiators are brought into proportion with fixed ones. Today's 100 W per kilogram makes coolant pointless.

| Part | Mass | Vacuum now | Vacuum new | One atmosphere new |
|---|---:|---:|---:|---:|
| `radPanelSm` | 10 kg | 200 W | 200 W | 200 W |
| `radPanelEdge` | 30 kg | 50 W | 600 W | 600 W |
| `radPanelLg` | 50 kg | 1 kW | 1 kW | 1 kW |
| `foldingRadSmall` | 50 kg | 5 kW | 1.5 kW | 2.1 kW |
| `foldingRadMed` | 250 kg | 25 kW | 7.5 kW | 10.5 kW |
| `foldingRadLarge` | 1000 kg | 50 kW | 30 kW | 42 kW |

Fixed: 20 W/kg, no pump. Folding: 30 W/kg, and a pump of 0.01 W per watt (300 W for the large one, where it was 0.125 W).

What that gives, for 10 kW beyond what a craft can already reject: 333 kg of folding radiator for ever, or 60 kg of ammonia for 19 minutes, recovered at the rate of whatever capacity is spare. Sixty kilograms of folding radiator absorbs what the ammonia does in about 1.7 hours, so coolant wins for peaks shorter than that and radiators for steady loads.

A folding radiator takes the length of its animation to extend, and KSP poses it (closes #157).

## 7. What makes heat

A definition declares a part's waste heat; nothing else puts heat on the loop.

- **Cryocoolers and RTGs**, as now.
- **Fuel cells**, new: 40 % of the energy of the hydrogen burnt, which is what their definitions' rates already imply (4.17 kW of hydrogen for 2.5 kW). 1.67 kW at full output for `FuelCell`, 8 kW for `FuelCellArray`, in proportion to output. A cell whose heat has nowhere to go is turned down.
- **Not** avionics, wheels, lights, antennas or crew: these shed their own, and never throttle for heat. A small probe or a pod on batteries never needs a radiator.

A craft powered by fuel cells alone does lose power if it overheats: first for its lesser loads, and for its avionics only when the loop cannot take even the heat of making their power. That follows from the cell being turned down, and is the player's to design around.

## 8. Overheating

An overheated ship risks its parts, never the whole ship.

- Equipment that can be turned down is turned down, and comes to no harm.
- Equipment that cannot be turned down is damaged by sitting at its temperature limit. The damage is to that part alone; it never destroys the part and never spreads.

In this piece only the RTG cannot be turned down. **Proposed, to be confirmed:** while at its limit it permanently loses electrical output, 0.1 % of what is left for each day (86 400 s) spent there, about 30 % in an Earth year. Its decay heat is unchanged, so what it no longer turns into electricity is more waste heat. This answers THERM-4's open question. A lone new RTG with no radiator makes 75 W more than it sheds, so it would wear; a small radiator prevents it.

Reactors, whose decay heat goes on after shutdown, are where the rule will bite.

## 9. Aerodynamic heating

None. Air heating never enters the coolant loop, and the loop never cools a part's skin. Ambient pressure sets a radiator's rating (§6.2); airflow does not.

## 10. What the player sees and does

Flight, the rack's Thermal section: the coolant's percentage and litres, warming or cooling, the time to 100 % or to cold; heat made against heat rejected; each evaporator with a switch and what it is spending; radiators with their rating now against their full one. An overview of a coolant-less craft leaves the gauge out.

```
THERMAL                         8.0 kW made · 7.5 kW rejected
COOLANT  ████████░░░░░░░░░░░░  41 %   100 L NH3   full in 3 h 42 m
EVAPORATOR                            OFF
```

Editor: the rack gains a thermal budget, as POW-28 is for power, from rated figures: heat made with everything at full; radiators' total at Kerbin's sunlight in the chosen attitude and in vacuum; the coolant's capacity; and how long it lasts with everything at full. Ammonia is offered where any fluid is.

## 11. Approaches considered

For the evaporator, whose capacity shrinks as it runs:

- **A. Steps (chosen).** Capacity comes off in steps of 1 %. No change to the solver's core; an event per step, only while evaporating. RTG decay and sunlight are handed over the same way.
- **B. Moving capacity in the solver's time layer.** Exact and with fewer events, but changes the most delicate code there is for one part.
- **C. A ledger outside the solver.** Heat has to throttle coolers and fuel cells, which is the solver's job.

## 12. What has to hold

Tests state these as invariants:
- Heat is conserved: made = rejected + evaporated + change in what the coolant holds, over any run, steps and splits included.
- The percentage is continuous across an evaporator step and a separation.
- A craft with no ammonia behaves as THERM-1 has it.
- A craft with no fixed radiators has the panel output POW-11 gave it.
- Results are the same on any number of workers, across a save and load, and in replay.
- An idle or steady vessel has no events from its coolant.

- A fuel cell never runs for the sake of a radiator, an evaporator or the coolant: with the sun covering the loads and the batteries full, a switched-on cell gives nothing.
- With heat capacity short, avionics on a fuel cell keep their power before a cooler keeps its cold.

## 13. Left to the builder

The step for ambient pressure; names of definition keys and messages; which stock model the evaporator borrows; layout of the UI within the existing look; the order of the work.
