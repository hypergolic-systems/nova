# Tanks

What a tank volume is, the tanks the player defines in it, how the player configures them, and what they lose to boil-off. How rules are written and kept: [`README.md`](README.md). Which tank feeds which engine, and in what order tanks drain, is in [`staging.md`](staging.md). How tanks are shown and edited is in `specs/ui-design.md` §5.1 and §8.

Terms: a *tank volume* is the physical part, a fixed number of litres. Within it the player defines one or more *tanks*, each holding one resource. A tank volume's *loadout* is the set of tanks it holds.

## 1. Resources

**TANK-1.** Nova's propellants are real substances in SI units. A tank holds litres. Each resource is defined once, in Nova's resource definitions, with a density in kg/L; whether it is a fluid (something a general-purpose tank volume can hold); and, for a resource that boils off, its loss under plain insulation as a share of capacity a day, its boiling point and its latent heat of vaporisation. A resource with none of the last three does not boil off. One resource, ammonia, is the coolant: a fluid that does not boil off, so its tanks have no insulation, whose definition also gives its specific heat, its swing from cold to warm and the heat that evaporates it. What it does for a vessel's heat is THERM-7 ([`thermal.md`](thermal.md)).

**TANK-2.** Amounts of fluid are litres and their rates litres per second. Electric charge is joules and its rate watts; it is held in batteries, never in tanks.

**TANK-3.** A tank volume that is not built for one thing can hold tanks of any *fluid* (TANK-1). A resource that is not a fluid, such as a solid propellant, is never in a tank volume (a solid motor carries its own: ENG-14).

## 2. Tank volumes and tanks

**TANK-4.** A tank volume is one fixed volume in litres. The player defines tanks within it; each tank is one resource, a capacity in litres and, for a resource that boils off, an insulation tier (TANK-11). A resource is in at most one tank of a tank volume.

**TANK-5.** A loadout fits when the sum over its tanks of capacity × (1 + the volume share of its insulation, TANK-12) is at most the tank volume's litres (with 10⁻⁶ L of slack for rounding). A change that would leave a loadout that does not fit is refused whole.

**TANK-9.** A tank volume has a maximum flow, in or out, given by its definition and shared by its tanks in proportion to their capacity.
Open: sharing in proportion to capacity is a working theory, not settled.
Open: is a flow limit wanted on each connection between stages, besides the limit per tank volume?

**TANK-10.** A tank volume's mass is its dry mass plus, for each tank, contents × density. It changes continuously as the tanks drain, boil-off included.

## 3. Insulation and cryocoolers

**TANK-11.** Insulation belongs to a tank of a resource that boils off (TANK-1), and the player chooses its tier. A tank of a resource that does not boil off has no insulation: it takes no room for it and has no tier to choose.

**TANK-12.** There are four tiers. Loss is a share of the resource's boil-off under plain insulation (TANK-1).

| Tier | Short name | Volume it takes, share of the tank's capacity | Loss, cooler off | Loss, cooler stage 1 | Loss, cooler stage 2 | Cooler efficiency, share of Carnot |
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

A 1000 L tank of a resource of 0.1 kg/L that loses 2 % a day under plain insulation, with a latent heat of 400 kJ/kg, takes in 9.26 W of heat. Under BAC the cooler removes 9 % of it, 0.833 W (the loss goes from 10 % down to 1 %); if the resource boils at 30 K, the cooler's coefficient is 0.2 × 30 ÷ 250 = 0.024, so it draws 34.7 W and gives off 35.5 W of heat. The colder the resource, the dearer its cooling.

**TANK-14.** A cooler that cannot run at full runs partly, and the tank's loss lies that far between its cooler-on and cooler-off figures; each stage degrades by itself. Two things starve a cooler: too little electrical power, and a heat bus with nowhere to put the cooler's heat.

**TANK-16.** A tank given a cooled tier in the editor launches with its cooler at its highest stage.

**TANK-17.** Changing a tank's tier keeps the room the tank takes in its tank volume: its capacity becomes that room ÷ (1 + the new tier's share). 1800 L under BAC is 1718.2 L under ZBO. No other tank moves, nothing free is taken, and changing back restores the capacity.

**TANK-18.** What each tier would do for a tank is known before it is chosen: the tank's boil-off, the cooler's electrical power and heat for each cooler stage, the litres its hardware takes, and what the tank would hold.

## 4. Boil-off

**TANK-19.** Boil-off is stated per Earth day of 86 400 s, as a percentage of capacity per day and as litres per day.

**TANK-20.** A tank loses a fixed fraction of its *capacity* per day, not of what it holds: the loss in litres per second is constant until the tank is empty. A 2000 L tank of a resource that loses 3 % a day under plain insulation loses 60 L a day whether it is full or nearly empty.

**TANK-21.** A tank does not vent. Venting overboard is a feature of particular hardware (a life-support system, for example) and is designed with it. Cabin atmosphere is not a tank: cabin CO₂ is a hazard level and cannot be vented by itself.

## 5. A new tank volume in the editor

**TANK-22.** A tank volume the player is to fill joins the craft *uninitialised*: it holds no tanks, and it is known to be not loaded.

**TANK-23.** When an uninitialised tank volume may feed an engine, it gets the default loadout for that engine: one tank for each of the engine's propellants, in the proportions it burns them by volume, filling the tank volume, each under plain insulation if its resource boils off. "May feed" is the rule of flight (STAGE-18): the engine draws from the tank volume. It may come to feed one when either is attached, or when the staging order or a feed mark changes (TANK-28).

**TANK-24.** Automatic loading only ever changes a tank volume the player has not interacted with. Any configuration by the player (a capacity, a resource, an insulation tier) makes the tank volume the player's, and from then on only the player's own commands change it.

**TANK-25.** A tank volume that was loaded automatically is also never loaded again: not when its engine is removed, and not when an engine that burns something else replaces it. The player's way back is to hand it back (TANK-45).

**TANK-26.** Where engines that burn different things come to an uninitialised tank volume in the same step, it is loaded for the one that fires first, then the first in the craft's part order.

**TANK-27.** Only engines load tank volumes. One reached only by an RCS thruster or a fuel cell stays uninitialised until the player loads it.

**TANK-28.** A change to the staging order can connect an engine to a tank volume, and loads it as attaching the engine would.

**TANK-29.** Some tank volumes are built for particular contents and hold their definition's loadout from the start, full: a tank volume made for one propellant, for example. Which these are is declared in each part's definition, not worked out. The player cannot give them another resource or balance them; the player can reset them to their definition's loadout, set the starting amount of what they hold (TANK-41), and empty them (TANK-39).

**TANK-30.** A tank volume that is not loaded launches empty, and launch is not refused.

## 6. What the player configures in the editor

**TANK-33.** A tank volume's loadout (its tanks, their resources, capacities and insulation) can be changed only in the editor. What the player can do with tanks in flight is in §8.

**TANK-36.** The player can grow or shrink one tank against what is free. It cannot grow past the free room or shrink below zero, and the other tanks keep their size.

**TANK-37.** A tank of a resource can be added when the tank volume has free room and does not already hold that resource. The new tank takes all that is free, is full, and has plain insulation if its resource boils off.

**TANK-38.** A tank can be given to another resource in place: its litres and its starting fill fraction are kept, and the resource must not already be in the tank volume. Given to a resource that does not boil off, it loses its insulation (TANK-11), and the room that took is freed; given to one that does, it has plain insulation.

**TANK-39.** Any tank can be removed, the last one too: a tank volume with no tanks is empty by the player's choice. An emptied tank volume launches empty and is not an unloaded one (TANK-22): nothing loads it again until the player balances it or hands it back (TANK-44, TANK-45).

**TANK-41.** Each tank has a starting amount the player sets between empty and full. A new tank starts full. Resizing a tank, or changing its tier, keeps its fill fraction. The craft is launched with exactly those amounts, and its mass in the editor counts them.

**TANK-43.** A change to a loadout that is refused comes with its reason, in the tank volume's terms: what was asked and the room it has.

## 7. Balance and handing back

**TANK-44.** Balance is an explicit instruction to load a tank volume for an engine: a tank for each of the engine's propellants, in its proportions. It keeps the tank volume's other tanks as they are and fills the room they leave. It keeps the insulation tier the player chose for each resource that stays; a resource new to the tank volume gets plain insulation if it boils off; capacities are fitted with the insulation counted.

**TANK-54.** Balance keeps how full each resource was: a resource that stays in the tank volume starts with the same fraction of its new capacity as it had of its old one; a resource Balance brings in is full. A tank volume loaded automatically is full.

**TANK-55.** Setting a starting amount, like any other change to a loadout, makes the tank volume the player's: automatic loading never touches it again (TANK-24), and it is no longer balanced for an engine. A tank volume with fixed contents (TANK-29) given back exactly its definition's loadout, full, counts as untouched.

**TANK-45.** A tank volume can be balanced only for an engine that draws from it. It keeps the engine it was last balanced for until its loadout is changed by hand. The player can also hand it back (*Automatic*): it is uninitialised again, so it is loaded at once for an engine that draws from it if one does (TANK-26), and is empty otherwise.

## 8. In flight

**TANK-48.** In flight each tank of each tank volume has an amount held, its capacity, and the rate at which the amount is changing; each resource has these totalled over the vessel.

**TANK-50.** In flight a tank with insulation above plain has its tier, its cooler's stage, the power its cooler draws, and the power it needs to run at full.

**TANK-52.** A running cryocooler is one of the vessel's electrical loads (served in the class POW-18 gives it), and its heat one of the vessel's heat sources.

**TANK-53.** The player can set a cooler's stage at any time in flight, per tank, from off up to its tier's highest stage. A stage the tier does not have is refused.
