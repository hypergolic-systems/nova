# Tanks

What a tank is, what it can hold, how the player configures it in the editor, what it loses to boil-off, and what is shown in flight. How rules are written and kept: [`README.md`](README.md). Which tank feeds which engine, and in what order tanks drain, is in [`staging.md`](staging.md).

Paths, unless written in full:
- *old code*: `legacy/Nova.Core/…` and `legacy/Nova/…`; *old data*: `legacy/configs/overrides/…`
- *old UI*: branch `main`, `ui/apps/nova/src/components/…` (`git show main:<path>`)
- *server*: `server/nova-server/src/…`; a test named without a file is in the file just cited
- *new UI*: `ui/apps/nova/src/…`

## 1. Resources

**TANK-1 · Designed · Ported.** Nova's propellants are real substances in SI units. A tank holds litres; a resource has a density in kg/L. The resources a tank can hold:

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

Source: owner, 2026-12-10 (DEC-1); numbers from old code `Nova.Core/Resources/Resource.cs`. Port: `data/Resources/Nova.toml` carries the same numbers.

**TANK-2 · Inherited · Ported.** Amounts of fluid are litres and their rates litres per second. Electric charge is joules and its rate watts; it is held in batteries, never in tanks.
Source: `Resource.cs` (`UnitDefinition`, the comment on Electric Charge). Port: `defs.rs` (units in key names); `craft.rs` `set_tank_loadout` refuses a resource with no density.

**TANK-3 · Provisional · Differs.** A tank that is not built for one thing can be given any *fluid*: every resource of TANK-1 except Solid Propellant, which only a solid motor's own casing holds.
Source: `defs.rs` (`fluid`, `holds`: "added in porting"); `craft.rs` `check_fits`. Port: differs from the old design, where the old UI and the old code disagreed with each other (DEC-70):
- the old UI offered six resources to add: Hydrazine, Liquid Hydrogen, Liquid Oxygen, Methane, RP-1, Xenon (`TankRowEditor.svelte` `ADDABLE_RESOURCES`). NTO was not offered, so no tank could be loaded for a hypergolic engine from the UI, and no tank's default contents include NTO;
- the old code accepted any registered resource, Solid Propellant, Electric Charge and Heat included (`Nova/Telemetry/NovaPartTopic.cs`, op `setTankCustom`);
- the new server offers NTO and refuses Solid Propellant and anything without mass.

## 2. Tank volumes

**TANK-4 · Inherited · Ported.** A tank part is one fixed volume in litres. The player divides it into *slices*; each slice is one resource, a capacity in litres and an insulation tier. A resource appears in at most one slice of a tank.
Source: old code `Nova.Core/Components/Propulsion/TankVolume.cs` (`Volume`, `Tanks`, `Tiers`); old UI `editor/TankRowEditor.svelte` (`addResource`, `changeSliceResource` refuse a resource already present). Port: `craft.rs` `set_tank_loadout` ("named twice"), `catalog.rs` `TankDef`, `TankVolumeDef`.

**TANK-5 · Inherited · Ported.** A loadout fits when the sum over its slices of capacity × (1 + the volume share of its insulation, TANK-12) is at most the tank's volume (with 10⁻⁶ L of slack for rounding). A loadout that does not fit is refused whole.
Source: `TankVolume.cs` header; `Nova/Components/ComponentFactory.cs` `CreateTankVolume`; `NovaPartTopic.cs` op `setTankInsulation`. Port: `defs.rs` `tank_footprint`, `craft.rs` `check_fits`; `tests/editor.rs` `a_loadout_fits_by_the_definition_loaders_rule_and_a_group_changes_together`.

**TANK-6 · Designed · Ported.** A stock liquid-fuel-and-oxidizer tank is 5 L per stock unit of its combined contents, at stock's dry mass: the FL-T400 (400 units) is 2000 L, the Rockomax Jumbo-64 32 000 L, the Kerbodyne S3-14400 72 000 L.
Source: owner, 2026-12-10 (DEC-2); old data `propulsion/fuelTank*.cfg`. Port: `data/Parts` (`[tank_volume] volume_l`), written from the old data by `just port-parts`.

**TANK-7 · Inherited · Ported.** Other stock tanks keep stock's propellant mass instead: monopropellant is 4 L of hydrazine per stock unit; xenon is 0.05 L per stock unit; a solid motor holds stock's propellant mass at 1.8 kg/L, rounded up to the next 5 L.
Source: old data, the rule followed by most parts (`specs/stock-parts.md` §3.2, §10.1). Port: `data/Parts`. For the owner (DEC-71): the owner's statement of 5 L per stock unit names no exception, and these three kinds do not follow it.

**TANK-8 · Designed · Ported.** Where the old data broke its own rule, the volume is corrected: the Twin-Boar's built-in tank is 32 000 L (was 6400); the Mk2 and Mk3 monopropellant fuselages are 1600 L and 8400 L (were 2000 and 10 500); ReStock Plus's three RCS tanks are 1600, 6600 and 30 L (were 2000, 8250, 37.5) and its Mk2 pod holds 80 L (was 20).
Source: owner, 2026-12-10 (DEC-3; `specs/stock-parts.md` §11 decision 11 and §10.1). Port: `data/Parts`, each file's header records its correction.

**TANK-9 · Inherited · Not ported.** A tank part has a maximum flow, in or out, shared by its slices in proportion to capacity: 1000 L/s for a fuel tank, 100 L/s for a monopropellant tank, 10 L/s for a xenon tank, and for a solid motor a rate sized to the motor.
Source: `TankVolume.cs` `OnBuildSystems` (`rate = MaxRate × capacity / Volume`); old data `maxRate`. Port: the definitions carry `max_rate_l_per_s`; the server reads it and applies no limit (`defs.rs` `UNUSED_ATTRIBUTES`; `resources.rs` header: "Not modelled: … pipe rate limits"). A limit per connection between stages is a separate open question: DEC-64.

**TANK-10 · Inherited · Ported.** A tank part's mass is its dry mass plus, for each slice, contents × density. It changes continuously as the tank drains, boil-off included.
Source: `Nova/Components/NovaTankModule.cs` `GetModuleMass`, `GetModuleMassChangeWhen`. Port: `world.rs` `Part::mass`.

## 3. Insulation and cryocoolers

**TANK-11 · Inherited · Ported.** Insulation is chosen per slice, and only matters for a resource that boils off (TANK-1: hydrogen, oxygen, methane). The editor offers the choice only on those slices.
Source: old UI `TankRowEditor.svelte` (`CRYO_RESOURCES`, `cryoSlices`); `TankVolume.cs` `SliceNetBoiloffFractionPerDay` (zero for a resource with no boil-off). Port: new UI `components/loadout/TankEditor.svelte` (tiers under each slice that boils off). As in the old code, the server accepts a tier on any slice and it then costs volume for nothing.

**TANK-12 · Designed · Ported.** There are four tiers. Loss is a share of the resource's boil-off under plain insulation (TANK-1).

| Tier | Short name | Volume it takes, share of the slice's capacity | Loss, cooler off | Loss, cooler stage 1 | Loss, cooler stage 2 | Cooler efficiency, share of Carnot |
|---|---|---:|---:|---:|---:|---|
| Multi-layer insulation | MLI | 0 | 100 % | | | no cooler |
| Heavy multi-layer insulation | Heavy MLI | 5 % | 10 % | | | no cooler |
| Broad-area cooling | BAC | 5 % | 10 % | 1 % | | 20 % |
| Zero boil-off | ZBO | 10 % | 10 % | 1 % | 0 | stage 1 is the BAC cooler; stage 2 works at 10 % |

Source: owner, 2026-12-11 (DEC-12); `Nova.Core/Components/Propulsion/InsulationTier.cs` `InsulationTierTable` (`MLI`, `HeavyMLI`, `BAC`, `ZBO`, `MaxStage`, `ActiveProfile`). Port: `catalog.rs` `tier_data`, `active_profile`, `cooling_max_stage`; `resources.rs` test `boil_off_at_every_tier_and_stage_is_the_old_designs_table`. The old UI's short name for the second tier was "HVY".

**TANK-13 · Designed · Ported.** A cooler draws electrical power in proportion to the heat it removes, and costs more the colder the resource:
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

Source: owner, 2026-12-11 (DEC-12); `TankVolume.cs` `SliceCumulativeEcWForStage`, `SliceCumulativeHeatWForStage`; `InsulationTier.cs` `AmbientK`. Port: `catalog.rs` `cooler_watts_per_litre`, `AMBIENT_K`; `resources.rs` test `a_cooler_takes_boil_off_from_its_tiers_passive_share_to_its_active_share_for_its_power`. Whether hydrogen should cost this much (about 125 W per 2000 L under BAC) is open: DEC-37.

**TANK-14 · Inherited · Differs.** A cooler that cannot run at full runs partly, and the slice's loss lies that far between its cooler-on and cooler-off figures; each stage degrades by itself. In the old design two things starve a cooler: too little electrical power, and a heat bus with nowhere to put the cooler's heat.
Source: `TankVolume.cs` `SliceNetBoiloffFractionPerDay`, `OnBuildSystems` (a device with an electric-charge input and a heat output). Port: the shortage of power is ported (`resources.rs` `Layout::build`; test `a_cooler_short_of_power_keeps_less_and_the_loss_goes_toward_the_passive_share`). The heat is not: the server works the cooler's heat out and reports it, nothing has to absorb it, and a cooler is never throttled for heat (`resources.rs` header; there is no thermal model).

**TANK-15 · Inherited · Ported.** When power is short, cryocoolers are served in the same class as avionics and landing-leg motors, ahead of ion engines.
Source: `TankVolume.cs` `OnBuildSystems` (`Priority.High`); `Nova.Core/Components/Control/Command.cs`, `Probe.cs` (`Priority.High`); `Propulsion/IonEngine.cs` (`Priority.Low`). Port: A shortage is shared between the coolers and the avionics, each getting the same fraction of what it asks. `resources.rs` `Layout::build` (the cooler is a load of class 0, with avionics); unit test `a_cooler_short_of_power_keeps_less_and_the_loss_goes_toward_the_passive_share`. Landing-leg motors and ion engines are not simulated yet. Whether this is the wanted order is still DEC-40.

**TANK-16 · Inherited · Ported.** A slice given a cooled tier in the editor launches with its cooler at its highest stage.
Source: `TankVolume.cs` constructor and `SetTiers` (`MaxStage`). Port: `world.rs` `Tank::new`.

**TANK-17 · Inherited · Ported.** Changing a slice's tier keeps the room the slice takes in the tank: its capacity becomes that room ÷ (1 + the new tier's share). 1800 L under BAC is 1718.2 L under ZBO. No other slice moves, nothing free is taken, and changing back restores the capacity.
Source: old UI `TankRowEditor.svelte` `setTier`, `capacityAfterTier`. Port: new UI `loadout/build.ts` `withTier`, `capacityUnder`; `loadout/loadout.test.ts`.

**TANK-18 · Inherited · Ported.** Pointing at a tier, or focusing it, shows what that tier would do before it is chosen: its name, the slice's boil-off, the cooler's electrical power and heat in watts, the litres its hardware takes, and what the slice would hold. With nothing pointed at, the figures are those of the tier the slice has.
Source: old UI `TankRowEditor.svelte` (`hovered`, `predictTier`, the thermal section). Port: new UI `loadout/build.ts` `tierPreview`, `components/loadout/TankEditor.svelte`; figures from the server's catalogue, one line per cooler stage (the old preview showed the cooler at full only).

## 4. Boil-off

**TANK-19 · Designed · Ported.** Boil-off is expressed per Earth day of 86 400 s: as a percentage of capacity per day to three decimals ("0.300 %/d") and, in flight, also as litres per day.
Source: owner, 2026-12-11 (DEC-12); old UI `TankRowEditor.svelte` `fmtFracPctPerDay`, `tanks/TanksView.svelte` `fmtBoiloff`. Port: new UI `components/loadout/codes.ts` `fmtPerDay`; `vessel/build.ts` (the note on a propellant row). `specs/ui-design.md` §13 item 1 still says boil-off is shown per hour; that text is out of date.

**TANK-20 · Inherited · Ported.** A slice loses a fixed fraction of its *capacity* per day, not of what it holds: the loss in litres per second is constant until the slice is empty. A 2000 L hydrogen slice under plain insulation loses 60 L a day whether it is full or nearly empty.
Source: `TankVolume.cs` `OnPostSolve` (`−Capacity × fraction ÷ 86 400`). Port: `resources.rs` `Layout::build` (`boiloff_per_second × capacity`); test `at_rest_only_boil_off_moves_and_the_generator_covers_the_avionics`.

**TANK-21 · Designed · Not ported.** Gas held in a tank can be vented overboard. Cabin atmosphere is not a tank: cabin CO₂ is a hazard level and cannot be vented by itself.
Source: owner (DEC-13; `specs/solver-spec.md` §3.4, §9 question 10). Port: the solver has vents (`server/nova-solver`), and the server uses them only for boil-off; no tank has a vent the player controls and there is no cabin. Which outputs vent by default, and whether venting is automatic or a valve, is open (DEC-46).

## 5. A new tank in the editor

**TANK-22 · Designed · Ported.** A tank the player is to fill joins the craft *uninitialised*: it holds nothing, and its row says so. (In the old design a new tank held its definition's default contents, full.)
Source: owner, 2026-12-11 (DEC-10). Port: `craft.rs` `DocPart::uninitialised`; `tests/editor.rs` `a_tank_is_empty_until_an_engine_is_connected_and_then_holds_what_that_engine_burns`.

**TANK-23 · Designed · Ported.** When the craft comes to connect an engine to an uninitialised tank, the tank is loaded for that engine: the engine's propellants in the proportions it burns them by volume, filling the tank's volume, under plain insulation. "Connected" means what it means in flight (STAGE-18): the engine draws from the tank.
Source: owner, 2026-12-11 (DEC-10). Port: `craft.rs` `load_new_tanks`, `engine_loadout`; `tests/editor.rs` `an_engine_left_burning_empties_exactly_the_tanks_the_editor_loaded_for_it_and_leaves_nothing_over`.

**TANK-24 · Designed · Ported.** Automatic loading only ever changes a tank the player has not interacted with. Any configuration by the player (a capacity, a resource, an insulation tier) makes the tank the player's, and from then on only the player's own commands change it.
Source: owner, 2026-12-11 (DEC-10). Port: `craft.rs` `load_new_tanks` (loads only where `uninitialised`), `set_tank_loadout`.

**TANK-25 · Provisional · Ported.** A tank that was loaded automatically is also never loaded again: not when its engine is removed, and not when an engine that burns something else replaces it. The player's way back is Automatic (TANK-45).
Source: `craft.rs` `load_new_tanks`; unit test `a_loaded_tank_is_never_loaded_again_whatever_engines_come_and_go`. The owner's decision speaks of tanks the player has touched; this goes further (DEC-72).

**TANK-26 · Provisional · Ported.** Where engines that burn different things come to an uninitialised tank in the same step, it is loaded for the one that fires first, then the first in the craft's part order.
Source: `craft.rs` `engines_drawing_from`; unit test `engines_of_different_chemistry_reaching_one_tank_together_load_it_for_the_first_to_fire`. Open: DEC-34.

**TANK-27 · Provisional · Ported.** Only engines load tanks. A tank reached only by an RCS thruster or a fuel cell stays uninitialised until the player loads it. A solid motor loads no tank.
Source: `craft.rs` `engines_drawing_from`. Open: DEC-35.

**TANK-28 · Provisional · Ported.** A change to the staging order can connect an engine to a tank, and loads the tank as attaching the engine would.
Source: `craft.rs` `set_stage`, `move_stage` (both call `load_new_tanks`); unit test `an_engine_loads_only_the_tanks_it_can_draw_from_and_staging_decides_that`. Open: DEC-36.

**TANK-29 · Provisional · Differs.** Some parts are not for the player to fill and hold their definition's contents from the start, full: a solid motor's casing, the monopropellant and xenon tanks, and the monopropellant in a pod. Which parts these are is declared in each part's definition (`[tank_volume] fixed_contents = true`), not worked out. Their row offers no other resource and no Balance, only Reset; the starting amount of what they hold can still be set (TANK-41), and they can be emptied (TANK-39).
Source: `defs.rs` (`fixed_contents`); `craft.rs` `starts_uninitialised`, `fixed_contents`; the 30 shipped definitions that carry the key (`data/Parts`: 14 solid motors, 13 hydrazine tanks and pods, 3 xenon tanks), written by `stock-census port` wherever the old patch listed a single resource; new UI `TankEditor.svelte` (`tank_fixed`); test `starting_amounts_and_an_emptied_tank_are_the_players_and_survive_undo_copy_balance_and_files`. Port: differs from the old design, in which every tank could be reconfigured (a xenon tank could be given hydrazine: old UI `TankRowEditor.svelte`). The server is not consistent with the UI either: for a fixed tank that is not restricted (`holds`) it still accepts any fluid, and only a solid motor is truly restricted (`check_fits`). Open: DEC-73.

**TANK-30 · Designed · Ported.** There is no list of warnings or notices about a craft. A tank that is not loaded says so in its own row, and the tanks heading counts them ("2 not loaded: they launch empty"). An unloaded tank launches empty, and launch is not refused.
Source: owner, 2026-12-11 (DEC-11). Port: `EditorCraft.notices` was removed in topic protocol version 8 (`specs/topic-protocol.md` §5.4); `craft.rs` `problem` does not consider tanks; new UI `components/loadout/TankLoadout.svelte`. How an empty tank is shown (dim, or as a caution) is open: DEC-43.

**TANK-31 · Designed · Ported.** A part that is detached and held keeps its tank loadout and gets it back when re-attached. Only deleting the part ends it.
Source: owner (DEC-9). Port: `craft.rs` `apply`; `tests/editor.rs` `a_detached_subtree_keeps_its_ids_and_configuration_and_a_deleted_part_loses_them`.

**TANK-32 · Provisional · Ported.** A copy of a tank (Alt-click, or a symmetry counterpart) starts with its source's loadout.
Source: `craft.rs` `apply` (`copy_of`); `tests/editor.rs` `a_copied_part_starts_with_its_sources_configuration_and_place_in_the_order`. Open: DEC-41.

## 6. What the player configures in the editor

**TANK-33 · Inherited · Ported.** A tank's loadout can be changed only in the editor. In flight the one thing the player sets on a tank is its cooler stage (TANK-53).
Source: `NovaPartTopic.cs` ops `setTankCustom`, `setTankInsulation` (rejected outside the editor), `setTankCooler`. Port: `SetTankLoadout` and `LoadTanksForEngine` act on the editor's document only; `core.rs` `op_set_tank_cooling`.

**TANK-34 · Inherited · Differs.** The editor lists every tank on the craft, one row each: its name, the resources it holds ("RP1 + LOX"), and a percentage. Right-clicking a tank in the scene opens its row and brings it into view.
Source: old UI `editor/TanksView.svelte` (`mixSummary`, `fillFraction`, `focusPartId`). Port: new UI `components/loadout/TankLoadout.svelte`; the percentage is how full the tank starts (what its slices start with over their capacity, `loadout/build.ts` `tankFill`), as in the old editor; `loadout/editor.test.ts` "lists the craft's tanks … how full it starts (TANK-34, TANK-41)". One difference: symmetric tanks loaded alike are one row (TANK-47). (From protocol 8 to the first port of 9 the figure was how much of the volume was taken, because every slice launched full.)

**TANK-35 · Inherited · Ported.** Open, a tank shows a bar to scale: each slice by the room it takes (capacity and insulation), with its resource code and its litres, and what is free as a labelled tile with its litres.
Source: old UI `TankRowEditor.svelte` (the capacity section; `footprintOf`, `unused`). Port: new UI `TankEditor.svelte`.

**TANK-36 · Inherited · Ported.** Dragging the right edge of a slice grows or shrinks that slice only, against what is free. It cannot grow past the free room or shrink below zero, and its neighbours keep their size.
Source: old UI `TankRowEditor.svelte` `onCapHandlePointerMove`. Port: new UI `loadout/build.ts` `withFootprint`; also from the keyboard and by typing a capacity, which are new.

**TANK-37 · Inherited · Ported.** A resource can be added when the tank has free room and does not already hold it. The new slice takes all that is free, is full, and has plain insulation.
Source: old UI `TankRowEditor.svelte` `addResource`. Port: new UI `loadout/build.ts` `withAdded`, `addable`. Which resources are offered: TANK-3.

**TANK-38 · Inherited · Ported.** A slice can be given to another resource in place: its litres are kept, and the resource must not already be in the tank.
Source: old UI `TankRowEditor.svelte` `changeSliceResource`. Port: The slice keeps what it starts with and its insulation tier too, whatever the new resource is (the old editor did; a storable can keep a tier that costs volume and does nothing). New UI `loadout/build.ts` `withResource`; tests `loadout.test.ts` ("TANK-38: another resource takes a slice's litres…"), `editor.test.ts` ("fills what is free, adds a resource, gives a slice to another resource, removes one"). A storable resource can therefore keep a tier that costs volume and does nothing, as in the old editor.

**TANK-39 · Inherited · Ported.** Any slice can be removed, the last one too: a tank with no slices is empty by the player's choice.
Source: old UI `TankRowEditor.svelte` `removeSlice`, `buildPayload`; `NovaPartTopic.cs` op `setTankCustom` (an empty list). Port: An emptied tank launches empty, is not counted as "not loaded" (TANK-30), and nothing loads it again until the player asks (Balance, or Automatic: TANK-45). The editor tells it apart from a tank not loaded yet (TANK-56). `craft.rs` `set_tank_loadout` (no slices; "automatic" is its own flag on the command); tests `starting_amounts_and_an_emptied_tank_are_the_players_and_survive_undo_copy_balance_and_files` (server), `editor.test.ts` "TANK-39: the last slice can be removed…", "tells an emptied tank from one not loaded yet", `loadout/server-e2e.test.ts` "TANK-39, TANK-22: an emptied tank and a tank not loaded yet are told apart" (UI against the server).

**TANK-40 · Inherited · Ported.** The editor shows the mass of each slice's contents and the tank's total.
Source: old UI `TankRowEditor.svelte` (`sumMass`, the per-slice tonnes). Port: new UI `TankEditor.svelte` (per slice; dry, propellant and loaded per part).

**TANK-41 · Inherited · Ported.** Each slice has a starting amount the player sets between empty and full: a slider, an Empty and a Full button, and the amount in litres and tonnes. A new slice starts full. Resizing a slice, or changing its tier, keeps its fill fraction.
Source: old UI `TankRowEditor.svelte` (`setContents`, `onFillPointerDown`, `fillFrac0`); `NovaPartTopic.cs` op `setTankCustom` (`[name, capacity, contents]`, contents within 0 to capacity). Port: The craft is launched with exactly those amounts, and its mass in the editor and in the craft list counts them (`craft.rs` `set_tank_loadout`, `world.rs` `launch_craft`; tests `a_craft_is_launched_with_its_starting_amounts_and_its_engine_burns_exactly_those`, `starting_amounts_and_an_emptied_tank_…`; in the game `nova-editor-loadout`). The editor has the slider (the vessel view's gauge, pressed or dragged; from the keyboard too: TANK-57), Empty and Full at its end, the litres (also typed), the share of the slice, and the slice's mass; the tank's bar draws each slice solid as far as it starts filled (`TankEditor.svelte`; `loadout/build.ts` `withAmount`, `amountAt`, `withCapacity`, `withTier`; `loadout.test.ts`; `editor.test.ts` "starting amounts and an emptied tank"; `loadout/server-e2e.test.ts` "TANK-41, TANK-40: starts a slice part full …").

**TANK-42 · Inherited · Differs.** The old editor applied each change a quarter of a second after the last edit, and had a Revert button that put back the loadout the tank had when its row was opened.
Source: old UI `TankRowEditor.svelte` (the live-apply effect, `revert`). Port: every change is sent at once as one whole loadout, and the editor is redrawn from the server's answer; there is no Revert. The craft bar's Undo steps back through the server's history instead (`specs/ui-design.md` §18.2, §19). Sending per change, against a draft with Apply, is open: DEC-32.

**TANK-43 · Provisional · Ported.** The editor does not decide whether a loadout fits. It shows what is free, sends what was asked, and shows the server's reason when a change is refused ("3890.0 L with its insulation is more than the 2800.0 L CT-2 Cryogenic Tank has room for").
Source: `craft.rs` `check_fits`; `specs/ui-design.md` §18.2. Open (the server refusing, against the UI greying out what would be refused): DEC-33.

**TANK-56 · Provisional · Ported.** In the editor a tank the player emptied and a tank not loaded yet look different. Not loaded: a grey advisory ring and the reason on its row, and open, a dashed outline reading "Nothing in it yet". Emptied: "emptied by hand" on its row with no mark, and open, the empty bar reading "Emptied by hand" and what would fill it again. Both read "empty" where the percentage would be, and the tanks heading counts each ("1 not loaded: it launches empty; 1 emptied by hand").
Source: new UI `TankLoadout.svelte`, `TankEditor.svelte`; `loadout/server-e2e.test.ts` "TANK-39, TANK-22 …". Open: DEC-108.

**TANK-57 · Provisional · Ported.** The starting-amount slider sends one change when it is let go, and one per key: Left and Right a hundredth of the slice, Shift or Page Up and Down a tenth, Home empty, End full. Within half a percent of either end it lands on that end exactly; otherwise amounts are kept to a tenth of a litre. While the pointer holds it, the slider and the tank's bar follow the pointer ahead of the server; nothing else does.
Source: new UI `TankEditor.svelte` (`onfilldown`, `onfillkey`), `loadout/build.ts` `amountAt`; `editor.test.ts` "sets an amount by dragging …", "sets an amount from the keyboard …". Open: DEC-109.

**TANK-47 · Provisional · Ported.** In the editor, symmetric tanks that are loaded alike are one row with a count and are changed together in one step; a member loaded differently is a row of its own. (The old editor listed every tank separately and changed one at a time.)
Source: new UI `loadout/build.ts` `tankGroups`; `SetTankLoadout { parts }` is all or nothing (`craft.rs` `set_tank_loadout`).

## 7. Balance and Automatic

**TANK-44 · Designed · Differs.** Balance is an explicit instruction to load a tank for an engine: the engine's propellants in its proportions. It keeps the insulation tier the player chose for each resource that stays; a resource new to the tank gets plain insulation; capacities are fitted with the insulation counted.
Source: owner, 2026-12-11 (DEC-10). Port: `craft.rs` `load_tanks_for_engine`; unit test `loading_for_an_engine_on_request_is_the_same_loading_and_refuses_what_it_cannot_do`; new UI `TankEditor.svelte`. The new Balance and the old one do different things (DEC-74):

| | Old Balance | New Balance |
|---|---|---|
| Offered when | the tank already holds Liquid Oxygen and at least one of RP-1, Liquid Hydrogen, Methane | an engine draws from the tank |
| For which engine | none in particular: fixed ratios in the UI (TANK-46) | the engine on whose row the button is |
| What it fills | the room the fuel and oxygen slices already take; free room stays free | the whole tank |
| Other slices (hydrazine, xenon) | untouched | removed: resources the engine does not burn go |
| Two fuels in one tank | their split is kept; oxygen is fitted to both | only the one engine's propellants remain |
| Hypergolic and monopropellant engines | not possible | possible |

Old source: old UI `TankRowEditor.svelte` `canBalance`, `balance`. The owner's words were that Balance "never discards what was configured"; the new Balance keeps insulation and discards other slices.

**TANK-54 · Inherited · Ported.** Balance keeps how full each resource was: a resource that stays in the tank starts with the same fraction of its new capacity as it had of its old one; a resource Balance brings in is full. A tank loaded automatically is full.
Source: old UI `TankRowEditor.svelte` `balance` ("Capture each slice's fill fraction BEFORE mutating capacity"), `addResource` (full). Port: `craft.rs` `load_tanks_for_engine`, `load_new_tanks`; test `starting_amounts_and_an_emptied_tank_…`. (What Balance does to the slices the engine does not burn is TANK-44 and DEC-74, unchanged here.)

**TANK-55 · Provisional · Ported.** Setting a starting amount, like any other change to a loadout, makes the tank the player's: automatic loading never touches it again (TANK-24), and it is no longer marked as balanced for an engine. A fixed part (TANK-29) given back exactly its definition's contents, full, counts as untouched.
Source: `craft.rs` `set_tank_loadout`, `put_loadouts`. Open: DEC-95.

**TANK-45 · Provisional · Ported.** Balance is offered only for engines that draw from the tank, the server's choice first, each with the stage it fires in and what it burns as percentages by volume. The engine a tank was last balanced for is marked until the loadout is changed by hand. *Automatic* hands the tank back: it is uninitialised again, so it is loaded at once for an engine that draws from it if one does, and is empty otherwise.
Source: `craft.rs` `load_tanks_for_engine`, `set_tank_loadout` (`automatic`), `PartConfig::loaded_for`; `specs/ui-design.md` §18.5.

**TANK-46 · Inherited · Differs.** The old Balance used its own ratios of oxygen to fuel by volume: 1.5 for RP-1, 1.25 for methane, and 0.26 ÷ 0.74 = 0.351 for hydrogen.
Source: old UI `TankRowEditor.svelte` `LOX_PER_FUEL`. Port: the new Balance takes the ratio from the engine's definition. For hydrogen that is 1 ÷ 3 = 0.333, because the old UI's figure disagreed with the old engines' own (ENG-2): a tank balanced by the old UI left about 5 % of its oxygen unburned.

## 8. In flight

**TANK-48 · Inherited · Differs.** In flight the tanks view shows, for each resource in each tank part, the amount held over its capacity and the rate at which it is changing. It has two arrangements the player switches between: by part (the default) and by resource, where each resource shows its total, its total rate, and then each part.
Source: old UI `tanks/TanksView.svelte` (`byResource`, `partTankResources`, `resourceGroups`). Port: the new vessel view has the by-resource arrangement only: one row per propellant over the vessel, opening to its tanks (new UI `vessel/build.ts`, `vessel/adapters/server-build.ts`; `specs/ui-design.md` §16.4). The by-part arrangement is gone. Open: DEC-77.

**TANK-49 · Inherited · Ported.** A resource that is boiling off shows the loss under its row, in litres per day and percent of capacity per day (TANK-19), for each part and for the resource as a whole.
Source: old UI `tanks/TanksView.svelte` `partBoiloff`, `groupBoiloff`. Port: new UI `vessel/build.ts` (the row's note); shown on the propellant's row.

**TANK-50 · Inherited · Ported.** A slice with insulation above plain shows a cooling line with its tier. On BAC and ZBO the line carries the cooler's stage and a control that steps it: off and on for BAC; off, stage 1, stage 2 for ZBO.
Source: old UI `tanks/TanksView.svelte` (`coolingSubLine`, `tankStageLabel`, `cycleCoolingFor`). Port: new UI `vessel/adapters/server-build.ts` (the cooler line and its stage controls). New: the line also says what the cooler draws against what it needs ("84.0 W of 210 W").

**TANK-51 · Inherited · Differs.** A tank row turns to a caution below 30 % full and to an alert below 10 %.
Source: old UI `tanks/TanksView.svelte` `fillColor`. Port: the new UI raises no caution from a level alone; cautions come from notices and forecasts the simulation is to give, and none is served yet (`specs/ui-design.md` §16.6). A tank running low is therefore not flagged at all today. Open: DEC-77.

**TANK-52 · Inherited · Differs.** A running cryocooler appears among the vessel's electrical loads, and its heat among the vessel's heat sources.
Source: `Nova.Core/Telemetry/PartFormatter.cs` (the `T` frame: `coolerEcW`, `coolerHeatW`); old UI `power/PowerView.svelte`, `thermal/ThermalView.svelte`. Port: electrical loads are ported (`topics.rs`, `PowerDeviceKind::Cryocooler`). The heat is reported per slice and shown nowhere as a heat source: the server serves no thermal topic.

**TANK-53 · Inherited · Ported.** The player can set a cooler's stage at any time in flight, per slice, from off up to its tier's highest stage. A stage the tier does not have is refused.
Source: `NovaPartTopic.cs` op `setTankCooler`; `TankVolume.cs` `SetCoolerStages`. Port: `core.rs` `op_set_tank_cooling`.

## 9. Noted, not rules

- **Default contents.** In the old data a stock fuel tank's default contents are RP-1 40 % and oxygen 60 % by volume (the kerolox mixture), but ReStock Plus's fuel tanks default to 45 % and 55 % (stock's own 9 : 11), which no Nova engine burns evenly. Since TANK-22 a definition's contents are only what a fixture craft or a fixed tank holds, so this no longer reaches the player.
- **Two operations.** The old editor changed a loadout with two messages (contents, then insulation), and the first reset every tier to plain insulation (`TankVolume.cs` `Reconfigure`). The new one sends one whole loadout.
