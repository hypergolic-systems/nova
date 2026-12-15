# Tanks

What a tank is, what it can hold, how the player configures it, and what it loses to boil-off. How rules are written and kept: [`README.md`](README.md). Which tank feeds which engine, and in what order tanks drain, is in [`staging.md`](staging.md). How tanks are shown and edited is in `specs/ui-design.md` §5.1 and §8.

## 1. Resources

**TANK-1.** Nova's propellants are real substances in SI units. A tank holds litres; a resource has a density in kg/L. The resources a tank can hold:

| Resource | Code | Density, kg/L | Boil-off under plain insulation, % of capacity per day | Boiling point, K | Latent heat, J/kg |
|---|---|---:|---:|---:|---:|
| Liquid Hydrogen | LH2 | 0.07 | 3 | 20.3 | 446 000 |
| Liquid Oxygen | LOX | 1.2 | 1 | 90.2 | 213 000 |
| Methane | CH4 | 0.42 | 0.5 | 111.7 | 510 000 |
| RP-1 | RP-1 | 0.8 | none | | |
| Hydrazine | N2H4 | 1.0 | none | | |
| NTO | NTO | 1.45 | none | | |
| Xenon | Xe | 2 | none | | |
| Solid Propellant | APCP | 1.8 | none | | |

**TANK-2.** Amounts of fluid are litres and their rates litres per second. Electric charge is joules and its rate watts; it is held in batteries, never in tanks.

**TANK-3.** A tank that is not built for one thing can be given any *fluid*: every resource of TANK-1 except Solid Propellant, which only a solid motor's own casing holds.

## 2. Tank volumes

**TANK-4.** A tank part is one fixed volume in litres. The player divides it into *slices*; each slice is one resource, a capacity in litres and an insulation tier. A resource appears in at most one slice of a tank.

**TANK-5.** A loadout fits when the sum over its slices of capacity × (1 + the volume share of its insulation, TANK-12) is at most the tank's volume (with 10⁻⁶ L of slack for rounding). A loadout that does not fit is refused whole.

**TANK-58.** A loadout is changed as one whole: every change sets all of a tank's slices at once (resource, capacity, insulation tier, starting amount), and is fitted or refused as a whole (TANK-5).

**TANK-6.** A stock liquid-fuel-and-oxidizer tank is 5 L per stock unit of its combined contents, at stock's dry mass: the FL-T400 (400 units) is 2000 L, the Rockomax Jumbo-64 32 000 L, the Kerbodyne S3-14400 72 000 L.

**TANK-7.** Other stock tanks keep stock's propellant mass instead: monopropellant is 4 L of hydrazine per stock unit; xenon is 0.05 L per stock unit; a solid motor holds stock's propellant mass at 1.8 kg/L, rounded up to the next 5 L.

**TANK-8.** These parts' volumes follow TANK-6 and TANK-7: the Twin-Boar's built-in tank is 32 000 L; the Mk2 and Mk3 monopropellant fuselages are 1600 L and 8400 L; ReStock Plus's three RCS tanks are 1600, 6600 and 30 L, and its Mk2 pod holds 80 L.

**TANK-9.** A tank part has a maximum flow, in or out, shared by its slices in proportion to capacity: 1000 L/s for a fuel tank, 100 L/s for a monopropellant tank, 10 L/s for a xenon tank, and for a solid motor a rate sized to the motor.
Open: is a flow limit wanted on each connection between stages, besides the limit per tank?

**TANK-10.** A tank part's mass is its dry mass plus, for each slice, contents × density. It changes continuously as the tank drains, boil-off included.

## 3. Insulation and cryocoolers

**TANK-11.** Insulation is chosen per slice, and only matters for a resource that boils off (TANK-1: hydrogen, oxygen, methane). The player chooses a tier only for a slice of such a resource.
Open: when a slice is given to a resource that does not boil off (TANK-38), does it keep its insulation tier or lose it?

**TANK-12.** There are four tiers. Loss is a share of the resource's boil-off under plain insulation (TANK-1).

| Tier | Short name | Volume it takes, share of the slice's capacity | Loss, cooler off | Loss, cooler stage 1 | Loss, cooler stage 2 | Cooler efficiency, share of Carnot |
|---|---|---:|---:|---:|---:|---|
| Multi-layer insulation | MLI | 0 | 100 % | | | no cooler |
| Heavy multi-layer insulation | Heavy MLI | 5 % | 10 % | | | no cooler |
| Broad-area cooling | BAC | 5 % | 10 % | 1 % | | 20 % |
| Zero boil-off | ZBO | 10 % | 10 % | 1 % | 0 | stage 1 is the BAC cooler; stage 2 works at 10 % |

**TANK-13.** A cooler draws electrical power in proportion to the heat it removes, and costs more the colder the resource:
- heat leaking in through plain insulation, W = capacity (L) × boil-off per day × density (kg/L) × latent heat (J/kg) ÷ 86 400;
- the cooler removes the share between its tier's cooler-off and cooler-on losses;
- its coefficient of performance is its Carnot share × boiling point ÷ (280 K − boiling point); 280 K is a constant, wherever the vessel is;
- electrical power = heat removed ÷ coefficient; heat given off = electrical power × (1 + coefficient).

Worked from those formulas, per 1000 L of capacity:

| Resource | BAC cooler: power, W | BAC cooler: heat, W | ZBO, both stages: power, W | ZBO, both stages: heat, W |
|---|---:|---:|---:|---:|
| Liquid Hydrogen | 62.4 | 63.4 | 138.7 | 139.8 |
| Liquid Oxygen | 28.0 | 30.7 | 62.2 | 65.2 |
| Methane | 8.4 | 9.5 | 18.7 | 19.9 |

**TANK-14.** A cooler that cannot run at full runs partly, and the slice's loss lies that far between its cooler-on and cooler-off figures; each stage degrades by itself. Two things starve a cooler: too little electrical power, and a heat bus with nowhere to put the cooler's heat.

**TANK-15.** When power is short, cryocoolers are served after avionics and ahead of ion engines, in the second class of POW-18. Within the class a shortage is shared, each load getting the same fraction of what it asks.

**TANK-16.** A slice given a cooled tier in the editor launches with its cooler at its highest stage.

**TANK-17.** Changing a slice's tier keeps the room the slice takes in the tank: its capacity becomes that room ÷ (1 + the new tier's share). 1800 L under BAC is 1718.2 L under ZBO. No other slice moves, nothing free is taken, and changing back restores the capacity.

**TANK-18.** What each tier would do for a slice is known before it is chosen: the slice's boil-off, the cooler's electrical power and heat for each cooler stage, the litres its hardware takes, and what the slice would hold.

## 4. Boil-off

**TANK-19.** Boil-off is stated per Earth day of 86 400 s, as a percentage of capacity per day and as litres per day.

**TANK-20.** A slice loses a fixed fraction of its *capacity* per day, not of what it holds: the loss in litres per second is constant until the slice is empty. A 2000 L hydrogen slice under plain insulation loses 60 L a day whether it is full or nearly empty.

**TANK-21.** A tank does not vent. Venting overboard is a feature of particular hardware (a life-support system, for example) and is designed with it. Cabin atmosphere is not a tank: cabin CO₂ is a hazard level and cannot be vented by itself.

## 5. A new tank in the editor

**TANK-22.** A tank the player is to fill joins the craft *uninitialised*: it holds nothing, and it is known to be not loaded.

**TANK-23.** When the craft comes to connect an engine to an uninitialised tank, the tank is loaded for that engine: the engine's propellants in the proportions it burns them by volume, filling the tank's volume, under plain insulation. "Connected" means what it means in flight (STAGE-18): the engine draws from the tank.

**TANK-24.** Automatic loading only ever changes a tank the player has not interacted with. Any configuration by the player (a capacity, a resource, an insulation tier) makes the tank the player's, and from then on only the player's own commands change it.

**TANK-25.** A tank that was loaded automatically is also never loaded again: not when its engine is removed, and not when an engine that burns something else replaces it. The player's way back is to hand the tank back (TANK-45).

**TANK-26.** Where engines that burn different things come to an uninitialised tank in the same step, it is loaded for the one that fires first, then the first in the craft's part order.

**TANK-27.** Only engines load tanks. A tank reached only by an RCS thruster or a fuel cell stays uninitialised until the player loads it. A solid motor loads no tank.

**TANK-28.** A change to the staging order can connect an engine to a tank, and loads the tank as attaching the engine would.

**TANK-29.** Some parts are not for the player to fill and hold their definition's contents from the start, full: a solid motor's casing, the monopropellant and xenon tanks, and the monopropellant in a pod. Which parts these are is declared in each part's definition (`[tank_volume] fixed_contents = true`), not worked out. The player cannot give them another resource or balance them; the player can reset them to their definition's contents, set the starting amount of what they hold (TANK-41), and empty them (TANK-39).

**TANK-30.** A tank that is not loaded launches empty, and launch is not refused.

**TANK-31.** A part that is detached and held keeps its tank loadout and gets it back when re-attached. Only deleting the part ends it.

**TANK-32.** A copy of a tank, or a symmetry counterpart, starts with its source's loadout.

## 6. What the player configures in the editor

**TANK-33.** A tank's loadout can be changed only in the editor. In flight the one thing the player sets on a tank is its cooler stage (TANK-53).

**TANK-47.** A change to a tank applies, in one step, to its symmetry counterparts that are loaded alike. A counterpart loaded differently is changed by itself.

**TANK-36.** The player can grow or shrink one slice against what is free. It cannot grow past the free room or shrink below zero, and the other slices keep their size.

**TANK-37.** A resource can be added when the tank has free room and does not already hold it. The new slice takes all that is free, is full, and has plain insulation.

**TANK-38.** A slice can be given to another resource in place: its litres and its starting fill fraction are kept, and the resource must not already be in the tank.

**TANK-39.** Any slice can be removed, the last one too: a tank with no slices is empty by the player's choice. An emptied tank launches empty and is not an unloaded tank (TANK-22): nothing loads it again until the player balances it or hands it back (TANK-44, TANK-45).

**TANK-41.** Each slice has a starting amount the player sets between empty and full. A new slice starts full. Resizing a slice, or changing its tier, keeps its fill fraction. The craft is launched with exactly those amounts, and its mass in the editor counts them.

**TANK-43.** A change to a loadout that is refused comes with its reason, in the tank's terms: what was asked and the room the tank has.

## 7. Balance and handing back

**TANK-44.** Balance is an explicit instruction to load a tank for an engine: the engine's propellants in its proportions. It keeps the tank's other slices as they are and fills the room they leave. It keeps the insulation tier the player chose for each resource that stays; a resource new to the tank gets plain insulation; capacities are fitted with the insulation counted.

**TANK-54.** Balance keeps how full each resource was: a resource that stays in the tank starts with the same fraction of its new capacity as it had of its old one; a resource Balance brings in is full. A tank loaded automatically is full.

**TANK-55.** Setting a starting amount, like any other change to a loadout, makes the tank the player's: automatic loading never touches it again (TANK-24), and it is no longer balanced for an engine. A fixed part (TANK-29) given back exactly its definition's contents, full, counts as untouched.

**TANK-45.** A tank can be balanced only for an engine that draws from it. The tank keeps the engine it was last balanced for until its loadout is changed by hand. The player can also hand the tank back (*Automatic*): it is uninitialised again, so it is loaded at once for an engine that draws from it if one does (TANK-26), and is empty otherwise.

## 8. In flight

**TANK-48.** In flight each slice of each tank has an amount held, its capacity, and the rate at which the amount is changing; each resource has these totalled over the vessel.

**TANK-50.** In flight a slice with insulation above plain has its tier, its cooler's stage, the power its cooler draws, and the power it needs to run at full.

**TANK-52.** A running cryocooler is one of the vessel's electrical loads, and its heat one of the vessel's heat sources.

**TANK-53.** The player can set a cooler's stage at any time in flight, per slice, from off up to its tier's highest stage. A stage the tier does not have is refused.
