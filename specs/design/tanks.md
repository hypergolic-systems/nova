# Tanks

What a tank is, what it can hold, how the player configures it in the editor, what it loses to boil-off, and what is shown in flight. How rules are written and kept: [`README.md`](README.md). Which tank feeds which engine, and in what order tanks drain, is in [`staging.md`](staging.md).

Paths, unless written in full:
- *old code*: `legacy/Nova.Core/…` and `legacy/Nova/…`; *old data*: `legacy/configs/overrides/…`
- *old UI*: commit `e18fcaa` (the old design, before the monorepo), `ui/apps/nova/src/components/…` (`git show e18fcaa:<path>`)

## 1. Resources

**TANK-1 · Designed.** Nova's propellants are real substances in SI units. A tank holds litres; a resource has a density in kg/L. The resources a tank can hold:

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

Source: owner, 2026-12-10 (DEC-1); numbers from old code `Nova.Core/Resources/Resource.cs`.

**TANK-2 · Inherited.** Amounts of fluid are litres and their rates litres per second. Electric charge is joules and its rate watts; it is held in batteries, never in tanks.
Source: `Resource.cs` (`UnitDefinition`, the comment on Electric Charge).

**TANK-3 · Provisional.** A tank that is not built for one thing can be given any *fluid*: every resource of TANK-1 except Solid Propellant, which only a solid motor's own casing holds.
Source: DEC-70. The old UI and the old code disagreed with each other:
- the old UI offered six resources to add: Hydrazine, Liquid Hydrogen, Liquid Oxygen, Methane, RP-1, Xenon (`TankRowEditor.svelte` `ADDABLE_RESOURCES`). NTO was not offered, so no tank could be loaded for a hypergolic engine from the UI, and no tank's default contents include NTO;
- the old code accepted any registered resource, Solid Propellant, Electric Charge and Heat included (`Nova/Telemetry/NovaPartTopic.cs`, op `setTankCustom`).

## 2. Tank volumes

**TANK-4 · Inherited.** A tank part is one fixed volume in litres. The player divides it into *slices*; each slice is one resource, a capacity in litres and an insulation tier. A resource appears in at most one slice of a tank.
Source: old code `Nova.Core/Components/Propulsion/TankVolume.cs` (`Volume`, `Tanks`, `Tiers`); old UI `editor/TankRowEditor.svelte` (`addResource`, `changeSliceResource` refuse a resource already present).

**TANK-5 · Inherited.** A loadout fits when the sum over its slices of capacity × (1 + the volume share of its insulation, TANK-12) is at most the tank's volume (with 10⁻⁶ L of slack for rounding). A loadout that does not fit is refused whole.
Source: `TankVolume.cs` header; `Nova/Components/ComponentFactory.cs` `CreateTankVolume`; `NovaPartTopic.cs` op `setTankInsulation`.

**TANK-6 · Designed.** A stock liquid-fuel-and-oxidizer tank is 5 L per stock unit of its combined contents, at stock's dry mass: the FL-T400 (400 units) is 2000 L, the Rockomax Jumbo-64 32 000 L, the Kerbodyne S3-14400 72 000 L.
Source: owner, 2026-12-10 (DEC-2); old data `propulsion/fuelTank*.cfg`.

**TANK-7 · Inherited.** Other stock tanks keep stock's propellant mass instead: monopropellant is 4 L of hydrazine per stock unit; xenon is 0.05 L per stock unit; a solid motor holds stock's propellant mass at 1.8 kg/L, rounded up to the next 5 L.
Source: old data, the rule followed by most parts (`specs/part-data.md` §5, §7). The owner's statement of 5 L per stock unit names no exception, and these three kinds do not follow it: DEC-71.

**TANK-8 · Designed.** Where the old data broke its own rule, the volume is corrected: the Twin-Boar's built-in tank is 32 000 L (was 6400); the Mk2 and Mk3 monopropellant fuselages are 1600 L and 8400 L (were 2000 and 10 500); ReStock Plus's three RCS tanks are 1600, 6600 and 30 L (were 2000, 8250, 37.5) and its Mk2 pod holds 80 L (was 20).
Source: owner, 2026-12-10 (DEC-3; `specs/part-data.md` §10 decision 11; `tools/stock-census/README.md` §10.1).

**TANK-9 · Inherited.** A tank part has a maximum flow, in or out, shared by its slices in proportion to capacity: 1000 L/s for a fuel tank, 100 L/s for a monopropellant tank, 10 L/s for a xenon tank, and for a solid motor a rate sized to the motor.
Source: `TankVolume.cs` `OnBuildSystems` (`rate = MaxRate × capacity / Volume`); old data `maxRate`. A limit per connection between stages is a separate open question: DEC-64.

**TANK-10 · Inherited.** A tank part's mass is its dry mass plus, for each slice, contents × density. It changes continuously as the tank drains, boil-off included.
Source: `Nova/Components/NovaTankModule.cs` `GetModuleMass`, `GetModuleMassChangeWhen`.

## 3. Insulation and cryocoolers

**TANK-11 · Inherited.** Insulation is chosen per slice, and only matters for a resource that boils off (TANK-1: hydrogen, oxygen, methane). The editor offers the choice only on those slices.
Source: old UI `TankRowEditor.svelte` (`CRYO_RESOURCES`, `cryoSlices`); `TankVolume.cs` `SliceNetBoiloffFractionPerDay` (zero for a resource with no boil-off). The old code accepts a tier on any slice, where it costs volume for nothing.

**TANK-12 · Designed.** There are four tiers. Loss is a share of the resource's boil-off under plain insulation (TANK-1).

| Tier | Short name | Volume it takes, share of the slice's capacity | Loss, cooler off | Loss, cooler stage 1 | Loss, cooler stage 2 | Cooler efficiency, share of Carnot |
|---|---|---:|---:|---:|---:|---|
| Multi-layer insulation | MLI | 0 | 100 % | | | no cooler |
| Heavy multi-layer insulation | Heavy MLI | 5 % | 10 % | | | no cooler |
| Broad-area cooling | BAC | 5 % | 10 % | 1 % | | 20 % |
| Zero boil-off | ZBO | 10 % | 10 % | 1 % | 0 | stage 1 is the BAC cooler; stage 2 works at 10 % |

Source: owner, 2026-12-11 (DEC-12); `Nova.Core/Components/Propulsion/InsulationTier.cs` `InsulationTierTable` (`MLI`, `HeavyMLI`, `BAC`, `ZBO`, `MaxStage`, `ActiveProfile`). The old UI's short name for the second tier was "HVY".

**TANK-13 · Designed.** A cooler draws electrical power in proportion to the heat it removes, and costs more the colder the resource:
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

Source: owner, 2026-12-11 (DEC-12); `TankVolume.cs` `SliceCumulativeEcWForStage`, `SliceCumulativeHeatWForStage`; `InsulationTier.cs` `AmbientK`. Whether hydrogen should cost this much (about 125 W per 2000 L under BAC) is open: DEC-37.

**TANK-14 · Inherited.** A cooler that cannot run at full runs partly, and the slice's loss lies that far between its cooler-on and cooler-off figures; each stage degrades by itself. In the old design two things starve a cooler: too little electrical power, and a heat bus with nowhere to put the cooler's heat.
Source: `TankVolume.cs` `SliceNetBoiloffFractionPerDay`, `OnBuildSystems` (a device with an electric-charge input and a heat output).

**TANK-15 · Inherited.** When power is short, cryocoolers are served in the same class as avionics and landing-leg motors, ahead of ion engines.
Source: `TankVolume.cs` `OnBuildSystems` (`Priority.High`); `Nova.Core/Components/Control/Command.cs`, `Probe.cs` (`Priority.High`); `Propulsion/IonEngine.cs` (`Priority.Low`). Within the class a shortage is shared, each load getting the same fraction of what it asks. Whether this is the wanted order is DEC-40.

**TANK-16 · Inherited.** A slice given a cooled tier in the editor launches with its cooler at its highest stage.
Source: `TankVolume.cs` constructor and `SetTiers` (`MaxStage`).

**TANK-17 · Inherited.** Changing a slice's tier keeps the room the slice takes in the tank: its capacity becomes that room ÷ (1 + the new tier's share). 1800 L under BAC is 1718.2 L under ZBO. No other slice moves, nothing free is taken, and changing back restores the capacity.
Source: old UI `TankRowEditor.svelte` `setTier`, `capacityAfterTier`.

**TANK-18 · Inherited.** Pointing at a tier, or focusing it, shows what that tier would do before it is chosen: its name, the slice's boil-off, the cooler's electrical power and heat in watts, the litres its hardware takes, and what the slice would hold. With nothing pointed at, the figures are those of the tier the slice has.
Source: old UI `TankRowEditor.svelte` (`hovered`, `predictTier`, the thermal section). The cooler's figures are given one line per cooler stage; the old preview showed the cooler at full only.

## 4. Boil-off

**TANK-19 · Designed.** Boil-off is expressed per Earth day of 86 400 s: as a percentage of capacity per day to three decimals ("0.300 %/d") and, in flight, also as litres per day.
Source: owner, 2026-12-11 (DEC-12); old UI `TankRowEditor.svelte` `fmtFracPctPerDay`, `tanks/TanksView.svelte` `fmtBoiloff`.

**TANK-20 · Inherited.** A slice loses a fixed fraction of its *capacity* per day, not of what it holds: the loss in litres per second is constant until the slice is empty. A 2000 L hydrogen slice under plain insulation loses 60 L a day whether it is full or nearly empty.
Source: `TankVolume.cs` `OnPostSolve` (`−Capacity × fraction ÷ 86 400`).

**TANK-21 · Designed.** Gas held in a tank can be vented overboard. Cabin atmosphere is not a tank: cabin CO₂ is a hazard level and cannot be vented by itself.
Source: owner (DEC-13; `specs/solver-spec.md` §3.4, §9 question 10). Which outputs vent by default, and whether venting is automatic or a valve, is open (DEC-46).

## 5. A new tank in the editor

**TANK-22 · Designed.** A tank the player is to fill joins the craft *uninitialised*: it holds nothing, and its row says so. (In the old design a new tank held its definition's default contents, full.)
Source: owner, 2026-12-11 (DEC-10).

**TANK-23 · Designed.** When the craft comes to connect an engine to an uninitialised tank, the tank is loaded for that engine: the engine's propellants in the proportions it burns them by volume, filling the tank's volume, under plain insulation. "Connected" means what it means in flight (STAGE-18): the engine draws from the tank.
Source: owner, 2026-12-11 (DEC-10).

**TANK-24 · Designed.** Automatic loading only ever changes a tank the player has not interacted with. Any configuration by the player (a capacity, a resource, an insulation tier) makes the tank the player's, and from then on only the player's own commands change it.
Source: owner, 2026-12-11 (DEC-10).

**TANK-25 · Provisional.** A tank that was loaded automatically is also never loaded again: not when its engine is removed, and not when an engine that burns something else replaces it. The player's way back is Automatic (TANK-45).
Source: DEC-72. The owner's decision speaks of tanks the player has touched; this goes further.

**TANK-26 · Provisional.** Where engines that burn different things come to an uninitialised tank in the same step, it is loaded for the one that fires first, then the first in the craft's part order.
Source: DEC-34.

**TANK-27 · Provisional.** Only engines load tanks. A tank reached only by an RCS thruster or a fuel cell stays uninitialised until the player loads it. A solid motor loads no tank.
Source: DEC-35.

**TANK-28 · Provisional.** A change to the staging order can connect an engine to a tank, and loads the tank as attaching the engine would.
Source: DEC-36.

**TANK-29 · Provisional.** Some parts are not for the player to fill and hold their definition's contents from the start, full: a solid motor's casing, the monopropellant and xenon tanks, and the monopropellant in a pod. Which parts these are is declared in each part's definition (`[tank_volume] fixed_contents = true`), not worked out. Their row offers no other resource and no Balance, only Reset; the starting amount of what they hold can still be set (TANK-41), and they can be emptied (TANK-39).
Source: DEC-73. The parts are the 30 whose old patch listed a single resource: 14 solid motors, 13 hydrazine tanks and pods, 3 xenon tanks. In the old design every tank could be reconfigured (a xenon tank could be given hydrazine: old UI `TankRowEditor.svelte`).

**TANK-30 · Designed.** There is no list of warnings or notices about a craft. A tank that is not loaded says so in its own row, and the tanks heading counts them ("2 not loaded: they launch empty"). An unloaded tank launches empty, and launch is not refused.
Source: owner, 2026-12-11 (DEC-11). How an empty tank is shown (dim, or as a caution) is open: DEC-43.

**TANK-31 · Designed.** A part that is detached and held keeps its tank loadout and gets it back when re-attached. Only deleting the part ends it.
Source: owner (DEC-9).

**TANK-32 · Provisional.** A copy of a tank (Alt-click, or a symmetry counterpart) starts with its source's loadout.
Source: DEC-41.

## 6. What the player configures in the editor

**TANK-33 · Inherited.** A tank's loadout can be changed only in the editor. In flight the one thing the player sets on a tank is its cooler stage (TANK-53).
Source: `NovaPartTopic.cs` ops `setTankCustom`, `setTankInsulation` (rejected outside the editor), `setTankCooler`.

**TANK-34 · Inherited.** The editor lists every tank on the craft, one row each: its name, the resources it holds ("RP1 + LOX"), and a percentage. Right-clicking a tank in the scene opens its row and brings it into view.
Source: old UI `editor/TanksView.svelte` (`mixSummary`, `fillFraction`, `focusPartId`). The percentage is how full the tank starts: what its slices start with over their capacity. Symmetric tanks loaded alike share one row: TANK-47.

**TANK-35 · Inherited.** Open, a tank shows a bar to scale: each slice by the room it takes (capacity and insulation), with its resource code and its litres, and what is free as a labelled tile with its litres.
Source: old UI `TankRowEditor.svelte` (the capacity section; `footprintOf`, `unused`).

**TANK-36 · Inherited.** Dragging the right edge of a slice grows or shrinks that slice only, against what is free. It cannot grow past the free room or shrink below zero, and its neighbours keep their size.
Source: old UI `TankRowEditor.svelte` `onCapHandlePointerMove`. A slice can also be resized from the keyboard and by typing a capacity, which the old editor did not offer.

**TANK-37 · Inherited.** A resource can be added when the tank has free room and does not already hold it. The new slice takes all that is free, is full, and has plain insulation.
Source: old UI `TankRowEditor.svelte` `addResource`. Which resources are offered: TANK-3.

**TANK-38 · Inherited.** A slice can be given to another resource in place: its litres are kept, and the resource must not already be in the tank.
Source: old UI `TankRowEditor.svelte` `changeSliceResource`. The slice keeps what it starts with and its insulation tier too, whatever the new resource is, as in the old editor: a storable resource can therefore keep a tier that costs volume and does nothing.

**TANK-39 · Inherited.** Any slice can be removed, the last one too: a tank with no slices is empty by the player's choice.
Source: old UI `TankRowEditor.svelte` `removeSlice`, `buildPayload`; `NovaPartTopic.cs` op `setTankCustom` (an empty list). An emptied tank launches empty, is not counted as "not loaded" (TANK-30), and nothing loads it again until the player asks (Balance, or Automatic: TANK-45). The editor tells it apart from a tank not loaded yet (TANK-56).

**TANK-40 · Inherited.** The editor shows the mass of each slice's contents and the tank's total.
Source: old UI `TankRowEditor.svelte` (`sumMass`, the per-slice tonnes).

**TANK-41 · Inherited.** Each slice has a starting amount the player sets between empty and full: a slider, an Empty and a Full button, and the amount in litres and tonnes. A new slice starts full. Resizing a slice, or changing its tier, keeps its fill fraction.
Source: old UI `TankRowEditor.svelte` (`setContents`, `onFillPointerDown`, `fillFrac0`); `NovaPartTopic.cs` op `setTankCustom` (`[name, capacity, contents]`, contents within 0 to capacity). The craft is launched with exactly those amounts, and its mass in the editor and in the craft list counts them. Beyond the old editor: the litres can be typed, the slider works from the keyboard (TANK-57), the share of the slice is shown, and the tank's bar draws each slice solid as far as it starts filled.

**TANK-42 · Inherited.** The old editor applied each change a quarter of a second after the last edit, and had a Revert button that put back the loadout the tank had when its row was opened.
Source: old UI `TankRowEditor.svelte` (the live-apply effect, `revert`). Sending per change, against a draft with Apply, is open: DEC-32.

**TANK-43 · Provisional.** The editor does not decide whether a loadout fits. It shows what is free, sends what was asked, and shows the server's reason when a change is refused ("3890.0 L with its insulation is more than the 2800.0 L CT-2 Cryogenic Tank has room for").
Source: DEC-33; `specs/ui-design.md` §18.2.

**TANK-56 · Provisional.** In the editor a tank the player emptied and a tank not loaded yet look different. Not loaded: a grey advisory ring and the reason on its row, and open, a dashed outline reading "Nothing in it yet". Emptied: "emptied by hand" on its row with no mark, and open, the empty bar reading "Emptied by hand" and what would fill it again. Both read "empty" where the percentage would be, and the tanks heading counts each ("1 not loaded: it launches empty; 1 emptied by hand").
Source: DEC-108.

**TANK-57 · Provisional.** The starting-amount slider sends one change when it is let go, and one per key: Left and Right a hundredth of the slice, Shift or Page Up and Down a tenth, Home empty, End full. Within half a percent of either end it lands on that end exactly; otherwise amounts are kept to a tenth of a litre. While the pointer holds it, the slider and the tank's bar follow the pointer ahead of the server; nothing else does.
Source: DEC-109.

**TANK-47 · Provisional.** In the editor, symmetric tanks that are loaded alike are one row with a count and are changed together in one step; a member loaded differently is a row of its own. (The old editor listed every tank separately and changed one at a time.)
Source: a choice made in building the editor; it has no entry in `decisions.md`.

## 7. Balance and Automatic

**TANK-44 · Designed.** Balance is an explicit instruction to load a tank for an engine: the engine's propellants in its proportions. It keeps the insulation tier the player chose for each resource that stays; a resource new to the tank gets plain insulation; capacities are fitted with the insulation counted.
Source: owner, 2026-12-11 (DEC-10). The old Balance and this one do different things, and which is wanted is open (DEC-74):

| | Old Balance | Balance |
|---|---|---|
| Offered when | the tank already holds Liquid Oxygen and at least one of RP-1, Liquid Hydrogen, Methane | an engine draws from the tank |
| For which engine | none in particular: fixed ratios in the UI (TANK-46) | the engine on whose row the button is |
| What it fills | the room the fuel and oxygen slices already take; free room stays free | the whole tank |
| Other slices (hydrazine, xenon) | untouched | removed: resources the engine does not burn go |
| Two fuels in one tank | their split is kept; oxygen is fitted to both | only the one engine's propellants remain |
| Hypergolic and monopropellant engines | not possible | possible |

Old source: old UI `TankRowEditor.svelte` `canBalance`, `balance`. The owner's words were that Balance "never discards what was configured"; this Balance keeps insulation and discards other slices.

**TANK-54 · Inherited.** Balance keeps how full each resource was: a resource that stays in the tank starts with the same fraction of its new capacity as it had of its old one; a resource Balance brings in is full. A tank loaded automatically is full.
Source: old UI `TankRowEditor.svelte` `balance` ("Capture each slice's fill fraction BEFORE mutating capacity"), `addResource` (full). (What Balance does to the slices the engine does not burn is TANK-44 and DEC-74, unchanged here.)

**TANK-55 · Provisional.** Setting a starting amount, like any other change to a loadout, makes the tank the player's: automatic loading never touches it again (TANK-24), and it is no longer marked as balanced for an engine. A fixed part (TANK-29) given back exactly its definition's contents, full, counts as untouched.
Source: DEC-95.

**TANK-45 · Provisional.** Balance is offered only for engines that draw from the tank, the engine automatic loading would choose (TANK-26) first, each with the stage it fires in and what it burns as percentages by volume. The engine a tank was last balanced for is marked until the loadout is changed by hand. *Automatic* hands the tank back: it is uninitialised again, so it is loaded at once for an engine that draws from it if one does, and is empty otherwise.
Source: `specs/ui-design.md` §18.5; it has no entry in `decisions.md`.

**TANK-46 · Inherited.** The old Balance used its own ratios of oxygen to fuel by volume: 1.5 for RP-1, 1.25 for methane, and 0.26 ÷ 0.74 = 0.351 for hydrogen.
Source: old UI `TankRowEditor.svelte` `LOX_PER_FUEL`. Balance takes the ratio from the engine's definition (DEC-76). For hydrogen that is 1 ÷ 3 = 0.333, because the old UI's figure disagreed with the old engines' own (ENG-2): a tank balanced by the old UI left about 5 % of its oxygen unburned.

## 8. In flight

**TANK-48 · Inherited.** In flight the tanks view shows, for each resource in each tank part, the amount held over its capacity and the rate at which it is changing. It has two arrangements the player switches between: by part (the default) and by resource, where each resource shows its total, its total rate, and then each part.
Source: old UI `tanks/TanksView.svelte` (`byResource`, `partTankResources`, `resourceGroups`). Whether the by-part arrangement is wanted, or only by resource (one row per propellant over the vessel, opening to its tanks: `specs/ui-design.md` §16.4), is open: DEC-77.

**TANK-49 · Inherited.** A resource that is boiling off shows the loss under its row, in litres per day and percent of capacity per day (TANK-19), for each part and for the resource as a whole.
Source: old UI `tanks/TanksView.svelte` `partBoiloff`, `groupBoiloff`.

**TANK-50 · Inherited.** A slice with insulation above plain shows a cooling line with its tier. On BAC and ZBO the line carries the cooler's stage and a control that steps it: off and on for BAC; off, stage 1, stage 2 for ZBO.
Source: old UI `tanks/TanksView.svelte` (`coolingSubLine`, `tankStageLabel`, `cycleCoolingFor`). Beyond the old view, the line also says what the cooler draws against what it needs ("84.0 W of 210 W").

**TANK-51 · Inherited.** A tank row turns to a caution below 30 % full and to an alert below 10 %.
Source: old UI `tanks/TanksView.svelte` `fillColor`. Whether a level alone should raise a caution, or cautions should come only from the simulation's notices and forecasts (`specs/ui-design.md` §16.6), is open: DEC-77.

**TANK-52 · Inherited.** A running cryocooler appears among the vessel's electrical loads, and its heat among the vessel's heat sources.
Source: `Nova.Core/Telemetry/PartFormatter.cs` (the `T` frame: `coolerEcW`, `coolerHeatW`); old UI `power/PowerView.svelte`, `thermal/ThermalView.svelte`.

**TANK-53 · Inherited.** The player can set a cooler's stage at any time in flight, per slice, from off up to its tier's highest stage. A stage the tier does not have is refused.
Source: `NovaPartTopic.cs` op `setTankCooler`; `TankVolume.cs` `SetCoolerStages`.

## 9. Noted, not rules

- **Default contents.** In the old data a stock fuel tank's default contents are RP-1 40 % and oxygen 60 % by volume (the kerolox mixture), but ReStock Plus's fuel tanks default to 45 % and 55 % (stock's own 9 : 11), which no Nova engine burns evenly. Since TANK-22 a definition's contents reach the player only in a fixed tank (TANK-29).
- **Two operations.** The old editor changed a loadout with two messages (contents, then insulation), and the first reset every tier to plain insulation (`TankVolume.cs` `Reconfigure`). A loadout is changed as one whole.
