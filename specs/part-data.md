# Part data

What makes a stock part a Nova part, what Nova does about each kind of stock module and behaviour, how the old design's part data becomes Nova's, and where the server takes its facts about parts from. It complements [`architecture.md`](architecture.md) (D7, D8, D10, D20, §5.6, §12), [`solver-spec.md`](solver-spec.md) and the behaviour rules in [`design/`](design/) (tanks, engines, power, staging).

The census of stock's parts against these rules (every count, the coverage matrix, the work items and their order, and what the old data got wrong) is analysis, not spec: it lives beside the tool that writes it, [`tools/stock-census/README.md`](../tools/stock-census/README.md).

## 1. What makes a part a Nova part

**No part has an identity in Nova unless it has been explicitly designed** (§10, decision 1). A part's definition (`data/Parts`) is checked in and hand-owned; nothing is generated into `data/`. There is no default rule that gives an undesigned part propellants or a mass, and no fallback: a stock part with no definition is not a Nova part. The server does not simulate it and it cannot be launched.

The definitions are Nova's old design for stock's and ReStock Plus's parts, carried over from its ModuleManager patches: SI units, real propellants, tanks as volumes (decision 2). They are checked in and edited by hand (decision 3). They depart from the old patches only by decision, each with its reason: designs not carried over (decision 10) and scaling errors corrected (§7, decision 11).

ReStock Plus's definitions are kept apart from stock's (`data/Parts/Restock`, beside `data/Parts/Stock`). They apply only on an install that has ReStock Plus.

**Nova's own parts.** Parts that are Nova's, not stock's or another mod's, have their KSP `PART` configs and models in `parts/` (installed as `GameData/Nova/Parts`) and their definitions in `data/Parts/Nova`. Their `PART` configs carry what KSP needs and nothing of Nova's design, as for any other part (D20). They are the Payload part and the Payload Adapter (`design/payloads.md`), both procedural (§9.1, `[shape]`), and the Coolant Evaporator (`design/thermal.md` THERM-8).

**A definition states everything designed about a part.** Every key is read and checked strictly and kept as written. The format is documented in the head of `server/nova-server/src/defs.rs` (§9).

**When the server takes a part over, the client strips every stock module and resource from its prefab and attaches one stateless Nova module**, except the stock modules on the keep-list (§8.3). Whatever stock did on that part that Nova does not replace stops existing.

**Parts with no definition by decision.** The old design's nuclear thermal engine is not carried over (decision 10): the LV-N (`nuclearEngine`) and ReStock Plus's Cherenkov (`restock-engine-cherenkov`) have no definition, and nothing in the format or `data/` models a nuclear thermal rocket. The old design also removed parts from the game with `!PART`: the jets and the RAPIER (no air-breathing model), the LiquidFuel-only fuselages (nothing burned LiquidFuel alone) and the stack separators (any decoupler could separate both sides). They have no definition. Under D20 nothing of Nova's edits a `PART` config, so "removed" would have to become "hidden by the client" (§11, question 15).

## 2. Sources of truth

| Fact | Source |
|---|---|
| A part's Nova design (mass, tanks, engines, every component) | Its definition in `data/Parts`. A mass or contents patch by another mod does not reach a Nova part, by design. Where a mod changes what a stock part *is* (the Oscar-B under ReStock Plus, patched to 18 units and 11.25 kg to fit its smaller model), the definition is a design decision to make for that install. |
| Resources (density, boil-off, boiling point, latent heat, the coolant's heat figures) | `data/Resources/Nova.toml` (§4). |
| A kerbal's mass | `data/Crew/kerbal.toml` (`[kerbal] mass_kg`, `design/crew.md` CREW-16): 45 kg, stock's figure for a kerbal in a suit. Stock's own crew and inventory mass add nothing. |
| The definition format | The head of `server/nova-server/src/defs.rs`, which documents every key. |
| That a part exists, and under which name | **KSP's report** (`ReportInstall`, `LoadedPart.name`): the post-patch truth. A definition is matched to `AvailablePart.name`, so a cloned or renamed part is defined under the name it ends up with, and a deleted one is a warning. The raw `PART` files are only the offline answer, before KSP connects. |
| A part's title | **KSP's report** (`AvailablePart.title`, already localised and patched). The files (`title`, through the localisation dictionary) only offline. |
| Attach nodes, per variant | KSP's report; offline, a file extracted from a report. Attach nodes stay out of part definitions (D20). A procedural part's are the server's, from its shape (§9.1), and replace KSP's report. |
| A part's bounding box, per variant | KSP's report (`LoadedPart.bounds`), from the prefab's renderers; for the payload envelope check (`design/payloads.md` PAY-17). |
| Transform names the client acts on (`engine.thrust_transform`, `engine.gimbal.transform`, `rcs.thruster_transform`, the solar and deploy names) | **KSP's report**: the client reads them from the prefab's stock modules *before* it strips them, and they override the definition's. The definition's value is the fallback for a part with no such stock module. ReStock renames these on stock engines in memory; the old design copied them at load for the same reason. |
| Whether a part is offered to the player (`category`, `TechHidden`), and career data | KSP's report, not the files, when the server needs them (an editor part list, a tech tree). ReStock Plus hides some of its parts only in memory. Career data: §11, question 18. |
| Crash tolerance, breaking forces | Nova's definition files (`[structure]`; §9.1): stock's `breakingForce`, `breakingTorque` and `crashTolerance`, transcribed once from each part's `PART` config as designed data (KSP's defaults where the config gives none), as dry masses were left as stock's. The server's physics breaks joints and destroys parts from them (`architecture.md` D34). |
| Temperature limits (`maxTemp`, `skinMaxTemp`) | KSP's report, from the compiled prefabs: the limits the server's heating works from (architecture D27). |
| A part's outer shape, per variant and per state where it changes shape | **KSP's model files** (`.mu`), read by the server; which meshes make the part and where they sit, **KSP's report** (`ReportPartGeometry`); offline, the `PART` config's `MODEL` nodes. The server builds a vessel's aerodynamics from it (`architecture.md` D28, §5.8). Stock's drag cubes are not used. |
| Aerodynamic figures: a wing's planform, a canopy's area and drag coefficient, a part's aerodynamic strength | Nova's definition files (`[wing]`, `[parachute]`, `[aero]`; §9.1). Never stock's `ModuleLiftingSurface` or `ModuleControlSurface` values. |

**The rule: for anything about a part that KSP knows, KSP's report at `ReportInstall` is the truth, because it is taken from the compiled prefabs after every patch; the raw files are the offline fallback for when no KSP is connected, exactly as extracted attach nodes are.** The server reads raw `.cfg` files (through `ksp-cfg`) only for what it needs before KSP speaks. Dry mass, resources and modules are never read from them: they are Nova's (D20).

By what a patch does to a part:

- **Creates or clones** (`+PART`): KSP reports it; a definition naming it applies; before a report the server does not know it exists, and a definition for it is a warning that the report clears.
- **Deletes** (`!PART`): KSP does not report it; its definition is a warning and is not used. Before a report the server would offer it; the report corrects that before any game starts, since no game starts without a report except in `--dev`.
- **Renames** (`@name`): a new part as far as Nova is concerned; a definition must name the name it ends up with.
- **Edits**: only the title and the transform names reach the server.

**ModuleManager.** Nova runs alongside ModuleManager and expects it on any modded install, since other mods (ReStock among them) load through it (decision 12). Nova never requires it, never ships a patch for it, and takes nothing of its own from it: Nova's own data is its TOML files, and Nova's design does not depend on ModuleManager patches of its own (D20).

**ModuleManager's ConfigCache is not a source.** It holds the whole patched config database and would give an offline server the post-patch part list and titles, but it exists only after a game run on that install, is stale after any file change (the server would have to reproduce ModuleManager's hash to trust it), holds localisation tags rather than titles, and lacks the attach nodes that come from models. If offline use of a modded install becomes real (a headless server with no KSP), the source is the same as for attach nodes: a file *extracted from KSP's report* on that install, grown to hold titles and transform names, not a second parser for another mod's cache.

## 3. Units

Mass in kg, force in N, impulse in N·s. Fluids in litres and litres per second, densities in kg/L. Electric charge and heat in joules, their rates in watts. Angles in degrees where a key says so (`range_deg`). A definition's key names carry their unit (`dry_mass_kg`, `volume_l`, `max_rate_l_per_s`, `power_w`).

## 4. Resources

Nova does not use stock's resources. It has its own, real substances defined in `data/Resources/Nova.toml`. The densities are gameplay values, round and near the real ones; the tank volumes and mixture ratios below are balanced against them.

| Resource | | kg/L | Boil-off a day, uncooled | Boils at | Notes |
|---|---|---:|---:|---:|---|
| Electric Charge | EC | – | – | – | Joules. A part holds it in a `[battery]`. |
| Heat | Heat | – | – | – | Joules. |
| RP-1 | RP-1 | 0.8 | – | – | Kerosene. |
| Liquid Oxygen | LOX | 1.2 | 1 % | 90.2 K | |
| Liquid Hydrogen | LH2 | 0.07 | 3 % | 20.3 K | |
| Methane | CH4 | 0.42 | 0.5 % | 111.7 K | |
| Hydrazine | N2H4 | 1.0 | – | – | Monopropellant, and the hypergolic fuel. |
| NTO | NTO | 1.45 | – | – | The hypergolic oxidiser. |
| Xenon | Xe | 2.0 | – | – | Supercritical, as Dawn carried it; stock's is about 1. |
| Solid Propellant | APCP | 1.8 | – | – | One pre-mixed grain. |
| Ammonia | NH3 | 0.6 | – | – | The coolant (`design/thermal.md` THERM-7): 4700 J/kg·K over a swing of 40 K, and 1.2 MJ/kg to evaporate. |

Boil-off is a fraction of the tank's *capacity* per Earth day under the plain insulation (MLI) every tank has by default; a tank can be given better (`heavy_mli`, `bac`, `zbo`), which takes 5–10 % of its volume. Every stock LF/Ox tank holds oxygen by default, so every one of them boils off 1 % of its oxygen capacity a day unless its insulation is changed. Over a launch that is grams; over a year in orbit it is the tank. (Behaviour: `design/tanks.md`.)

What stock's resources are to Nova:

| Stock resource | In Nova |
|---|---|
| LiquidFuel, Oxidizer | Gone. A tank is a volume holding real propellants (§5). |
| MonoPropellant | Hydrazine. |
| XenonGas | Xenon. |
| SolidFuel | Solid Propellant, in a tank volume that holds nothing else (`holds`; without it a booster could be refilled with oxygen). Whether a booster's propellant is private to its part is a proposal of §9.2. |
| ElectricCharge | Electric Charge in a `[battery]`, in joules. There is no fixed rate of exchange: batteries are sized by class of part (§7). |
| IntakeAir | Nothing: the jets have no design. |
| Ore, Ablator, EVA Propellant | No design. ISRU and EVA are deferred (decision 7); heat shields have no design (§11, question 16). |

**Resources stock lacks.** **Heat** is no resource a part holds: what makes it (RTGs, fuel cells, cryocoolers, ion engines) and what takes it off (radiators, evaporators) meet on the vessel's heat bus (`design/thermal.md`). **Ammonia** is a resource of Nova's: what is aboard is the bus's coolant (THERM-7), and evaporators boil it away (THERM-8). Part temperatures and re-entry heating are the server's too (architecture D27), from the limits KSP reports. **Life support** (D10: O₂, CO₂, water, food, waste, cabin atmospheres) has no part and no design yet; a crewed pod is supported without it (decision 8).

## 5. Tanks

A tank volume is a **fixed number of litres** (`[tank_volume]`: `volume_l`, and `max_rate_l_per_s`, the pipe capacity in or out) divided into tanks (`[[tank]]`: a resource, a capacity, an insulation tier). The definition's tanks are the *default loadout*; a craft may divide the volume differently, within Σ capacity × (1 + insulation penalty) ≤ volume. What the player may put in a tank, and how, is `design/tanks.md`.

A stock tank becomes a Nova tank by these rules, and every tank follows its rule:

- **LF/Ox tanks: 5 litres per stock unit**, which is stock's own `volume` for both resources, filled 40 % RP-1 and 60 % oxygen by volume: the kerolox mixture exactly, so a kerolox engine empties both together. An FL-T400 (180 + 220 units, 2000 kg) is 2000 L: 800 L of RP-1 and 1200 L of oxygen, 2080 kg. Dry masses are stock's.
- **Monopropellant: 4 litres of hydrazine per unit**, which is stock's mass exactly at hydrazine's 1 kg/L.
- **Solids: stock's propellant mass at 1.8 kg/L**, rounded up to the next 5 L.
- **Xenon: stock's mass at 2 kg/L**, so 0.05 L per unit.
- **Pipe rate** is one value per kind of tank: LF/Ox 1000 L/s, monopropellant 100 L/s, xenon 10 L/s; an engine's own tank is sized to the engine. A rate is not rescaled with a corrected volume.

A complete tank (`data/Parts/Stock/fuelTank.toml`):

```toml
part = "fuelTank"
group = "tanks.1-25m"   # its place in the editor's tree (data/Parts/groups.toml)
dry_mass_kg = 250          # stock's mass: the patch leaves it alone

# Stock holds 180 units of LiquidFuel and 220 units of Oxidizer (2000 kg); this
# holds 800 L of RP-1 and 1200 L of Liquid Oxygen (2080 kg).
[tank_volume]
volume_l = 2000
max_rate_l_per_s = 1000    # in or out, shared by the tanks

[[tank]]
resource = "RP-1"
capacity_l = 800

[[tank]]
resource = "Liquid Oxygen"
capacity_l = 1200
```

## 6. Mixtures and delta-v

An engine's propellants come from its `chemistry`: in the old design a `novaChemistry` tag on the part, expanded at load by `_finalize/chemistry.cfg`. Nova's definitions have the propellants written out and keep the tag.

| Chemistry | Propellants, by volume |
|---|---|
| `kerolox` | RP-1 2 : Liquid Oxygen 3 |
| `hydrolox` | Liquid Hydrogen 3 : Liquid Oxygen 1 |
| `methalox` | Methane 4 : Liquid Oxygen 5 |
| `hypergolic` | Hydrazine 1 : NTO 1 |
| `monoprop` | Hydrazine 1 |
| `ion` | Xenon 1 |
| `srb` | Solid Propellant 1 |

The ratios are gameplay values, by volume. The old design's own note: do not replace them with real volumetric mixture ratios without rebalancing every tank against them.

**The default loadout feeds kerolox engines only.** A methane, hydrogen or hypergolic engine under a stock tank burns nothing until the tank is filled for it. That is by design: the player configures tanks.

**The delta-v goal** (decision 2): a stock tank and engine are worth roughly the delta-v in Nova that they are in stock, with leeway for round propellant fractions. It is measured, not tuned (full tanks, vacuum Isp, the same dry masses and payload on both sides; the measurement is in the census). The departures that are design and stand (decision 11):

- **Hydrolox has about 40 % less delta-v than stock on stock-sized tanks** (decision 9): hydrogen stages need bigger tanks. Hydrogen at 0.07 kg/L and a 3:1 volume mixture put 0.35 kg in a litre where kerolox puts 1.04; an Isp of 436–462 s against stock's 315–350 does not make that up, and is not meant to. Nothing is resized for it.
- **Hypergolics have more**: the mixture is denser than stock's (1.225 kg/L).
- **Solids have more**: the propellant mass matches stock's and the vacuum Isp is raised (the Hammer 195 → 235 s, the Flea 165 → 225 s).
- **The ion engine has less**: the same xenon mass at 3100 s against stock's 4200 s.
- **The Skipper** has its Isp raised from 320 to 338 s.

## 7. Other conversion rules, and corrections

The old design's data follows rules of its own, inferred from the data, each followed by most of it. Besides the tank rules of §5:

- **A battery charges or discharges in an hour** (`max_rate_w` = capacity ÷ 3600 s). That is a convention of the data, not a rule of the game: the rate is the battery's own figure (`design/power.md` POW-4).
- **Batteries are sized by class of part**, not by stock's ElectricCharge: each is a round mass of battery at 50 Wh/kg (180 kJ/kg) chosen by class of part, as the old repository's commits say (`83e8a03`, `582d622`, `dcfa3bf`: "hand-tuned per size class (not from stock units…)"). Only the battery parts, whose own mass is the battery's, come out at 9 kJ per stock unit; 9 kJ per unit is not a rule. Every value is deliberate and is in the part's definition in `data/Parts`; none is derived from another figure of the part, and none is to be put on a rule of so many joules per unit of anything.
- **A reaction wheel draws 50 W per kN·m** of torque, averaged over its axes.
- **Dry mass is the part's own** (stock's).

**Corrections policy** (decision 11): what is a scaling error, or an inconsistency against the old design's own rules above, is corrected; design choices are not touched (mixture ratios, Isp, thrust, what a part holds by default, and the delta-v departures of §6). Rounding is not scale and is left alone. Each correction is written into the head of the definition it changes, with its reason, old value and new. The list of corrections is in the census.

## 8. Stock modules: what Nova does about each kind

Each stock module gets exactly one classification:

| | Meaning |
|---|---|
| **simulate** | The behaviour has resource, thermal, comms, science or crew consequences: it is the server's. Usually there is also a KSP-side presentation. |
| **KSP-side** | Physics or presentation the stateless Nova module performs in KSP from server state: forces, torques, joints, animations, meshes. |
| **keep stock** | The stock module stays on the prefab and runs untouched. Only for modules that meet the criteria of §8.3. |
| **drop** | Gone, or replaced wholesale by a Nova system. |
| **undecided** | The owner's call (§11). |

The classification of every stock module, and the area of work it belongs to, is recorded as data in `tools/stock-census/src/matrix.rs`; the census prints it. This section states the design for each area.

Decision 5 governs every driven system: **a stock module is not kept running under Nova's control with its PAW scrubbed.** For wheels and rovers the player's inputs go to the server, which models the physical response; SAS and attitude control live on the server. The rows of §8.2 and §8.5 written before that decision, which lean on driving stock's control-surface and wheel modules, are to be revisited against it (the parachute's row is: `design/aero.md` AERO-16, AERO-17).

### 8.1 Simulated on the server

What each area needs from the part schema and the solver:

| Area | Component | Solver and simulation features it leans on |
|---|---|---|
| `engine` | `[engine]` | A process with propellant input ports; reach by stage. |
| `engine-atm` | `[engine]` gains an Isp curve | Static pressure is the server's, from its atmosphere at the vessel's altitude (architecture D29). Thrust at fixed throttle varies during ascent: mass flow is constant, thrust is `Isp(p) × g₀ × ṁ`, so the *solver* is unaffected and only the thrust changes from tick to tick. (Stock holds fuel flow constant and scales thrust; follow that.) |
| `alternator` | An output port on the engine process | A producer tied to a load's activity: electrical output proportional to the engine's activity, not separately curtailable. A by-product that must be absorbed or discarded: make it discardable (solver spec §3.4). |
| `srb` | `[engine]` flags: throttle locked, no shutdown; a private tank | Demand is 1 from ignition to burnout. Private propellant: the tank sits on a node of its own, not the stage's. |
| `ion` | `[engine]` with an electrical input in watts | A process mixing resources. The old design added heat and trip thresholds; not required for stock parity. |
| `multimode` | `[[engine]]` (a list) with one active | Mode is discrete state changed by an operation; a re-solve at the switch. Also covers a part with two independent engines. |
| `jet` | `[engine]` with velocity and density curves; `[intake]` | A resource with no store. Intake supply and jet thrust depend on airspeed and air density every tick, so both are player-driven-rate quantities (arch §4 "the exception"): the air state is the server's each tick, and the server holds a tolerance before re-solving (solver spec §6.3). Spool-up is a ramp trajectory. |
| `rcs` | `[rcs]`: thrust per nozzle, Isp, propellants, transform name | Needs attitude allocation. A process per thruster block whose demand comes from allocation each tick. |
| `reaction-wheel` | `[reaction_wheel]`: torque per axis, watts at full torque | Needs attitude allocation. A load whose demand follows torque used. The old design buffered 10 s of charge to keep the solver out of the frame loop; with player-driven rates capped (arch §4) that should not be needed. |
| `command` | `command`, `[load]`; crew requirement, hibernation factor, control points | Control level is derived state: powered, crewed, linked. A threshold on the battery and, with comms, the link. |
| `solar-deploy` | `[solar]` with tracking and deploy | Exposure against sun angle is a held trajectory value for fixed panels on a rotating vessel; part-on-part shadowing is only knowable in KSP (§11, question 23). |
| `generator` | `[generator]` | The old RTG decayed (exponential-decay primitive, solver spec §6.3). Stock's does not. |
| `fuel-cell` | `[fuel_cell]` | Stock's runs whenever switched on; Nova's hysteresis thresholds are its own. |
| `light` | `[light]`: watts | An on/off load. |
| `thermal` | `[radiator]`, `[evaporator]`, core-heat parameters on converters and drills | One heat bus per vessel, whose store is the ammonia aboard (`design/thermal.md` THERM-1, THERM-7); an RTG has a thermal-mass store of its own (solver spec §6.3). |
| `resource-ops` | No part data beyond `[drain]` on the release valve | A drain is a process into a vent (solver spec §3.4). |
| `isru`, robotics controller, wheel motors | See §8.5 | |

**Attitude allocation** is one solve on the server across gimbals, RCS, reaction wheels and control surfaces per tick, in the physics step it acts in, limited by resources (arch §5.1). Gimbal, RCS and reaction wheels all depend on it.

### 8.2 KSP-side behaviour driven by server state

What the Nova module does in KSP, and what crosses the protocol. KSP draws: every force, contact and joint is the server's (architecture D27, D30), so no module applies a force or moves a part. "Server → client" is a part's state on the control channel (per part, on change, keyed by tick) or a directive; "Client → server" is a report or a command.

| Area | The Nova module does | Server → client | Client → server |
|---|---|---|---|
| `gimbal` | Rotates the gimbal transforms (names from the part's definition, overridden by KSP's report) to the server's deflection, for show; computes nothing | the gimbal's deflection | the gimbal's pivot and axes (`ReportPartGeometry`) |
| `engine-fx` | Drives the part's `EFFECTS` (`running`, `engage`, `flameout`, …) from thrust fraction and transitions *of state it is shown*, never of events; implements `IEngineStatus` and `IThrustProvider` so that kept `FXModuleAnimateThrottle` and `ModuleSurfaceFX` work unchanged (§8.3) | thrust fraction; ignited/flamed-out flags | – |
| `rcs` | Per-nozzle effect power at the server's throttle; computes nothing | each nozzle's throttle; the vessel's RCS switch, for its lamp | each nozzle's position and direction (`ReportPartGeometry`); stock's RCS key as a command (`SetRcs`) |
| `reaction-wheel` | Nothing: its torque acts in the server's physics | the wheel's torque, for display | – |
| `sas` | Nothing: SAS, its mode and the demand are the server's (arch D23, `design/control.md`), and stock's autopilot is switched off. KSP shows the SAS lamp and controls from the server's control point | the vessel's SAS switch, its mode and its control point | the player's raw stick and translation (`Input`, on the real-time channel); stock's SAS key as a command (`SetSas`); the control point's reference direction (`ReportPartGeometry`) |
| `jettison` | Shows the shroud while the server says the node below is occupied and the shroud not yet shed; on shedding, spawns the mesh as a physics object (cosmetic debris, never a vessel) | shroud state per part | – |
| `decoupler-radial`, `decoupler-omni` | Splits the puppet as a stack decoupler does, along one or two joints, as the directive says; the motion is the server's | `Separate` | – |
| `engine-plate` | Applies the node set the craft chose; scales the shroud | variant / node set in the vessel definition | attach nodes per set in `ReportInstall` |
| `variants` | Calls stock's `ModulePartVariants.SetVariant` (kept, with its editor UI off) from the vessel definition | variant name per part in the structure | which variants exist, with nodes |
| `parachute` | Poses the canopy's animations from the server's state, with the canopy trailing behind the craft in the air (the server decides when it opens, `design/aero.md` AERO-16; its drag is the canopy's in the server's aerodynamic model); the server breaks the part off when the dynamic pressure on an open canopy passes its strength (AERO-17) | the chute's state and its share of full drag as a `Ramp`; the break-up, as any other (`architecture.md` §5.5) | – |
| `deploy` | Samples the animation at the server's fraction | a `Ramp` per deployable (position, rate, bounds); a deployable broken, as a directive | – |
| `solar-deploy` | As `deploy`, plus aims the pivot at the sun (pure rendering) | deploy ramp | sun exposure fraction where part shadowing matters |
| `control-surface` | Poses the surface at the server's deflection and deploy state; its forces are the server's aerodynamic model's (`architecture.md` D27, D28, §5.8) | deflection per surface; flap and spoiler settings, deploy state, authority | – |
| `legs`, `wheels` | Poses the leg or wheel from the server's state (a leg's folding from its animation, its strut slid in by the travel used, its foot turned flat on the ground); its suspension, contact, friction and motor are the server's physics | deploy ramp; suspension stroke, steer and wheel speed; motor enable and power limit; brake; broken/repaired | – |
| `docking` | Poses the port from the server's state; acquiring, latching and undocking are the server's physics and structure changes (architecture D19) | `Separate` for undock; the docking as a directive; port state (ready, disabled, acquiring) | – |
| `grapple` | Poses the claw from the server's state; the attachment at the contact point is the server's | as docking, with a surface point instead of a port, plus pivot lock | – |
| `strut` | Draws the stretched mesh between the two parts named; the strut is a joint of the server's rigid vessel | strut pairs in the vessel definition; a broken strut, as a directive | strut pairs in `StructureChanged` (editor) |
| `fairing` | Builds the mesh and colliders from the cross-sections; ejects panels | cross-sections in the vessel definition; jettison | cross-sections from the editor; resulting mass (or the server computes it from the same formula) |
| `cargo-bay` | Nothing of its own: stock `ModuleCargoBay` asks an `IScalarModule` for door position, which the Nova module answers | door ramp | – |
| `launch-clamp` | Stretches the tower mesh to the ground; holding the vessel to the ground and releasing it are the server's physics | release (a `Separate` whose far side is the ground) | – |
| `crew`, `eva` | Mirrors the server's crew into stock `ProtoCrewMember` for portraits, IVA, hatches | crew per part in the vessel definition | `CrewEva`, `CrewBoard`, `CrewTransfer` |
| `robotics` | Poses the joints at the server's positions | target, speed limit, lock, motor state; joint positions | – |

### 8.3 Keeping a stock module running

Stripping every stock module is the default: a stock module left on a part would read and write `part.Resources` (empty), draw PAW buttons, register action groups and hold state Nova does not know about. A stock module may stay on a taken-over prefab (decision 4) only if all of these hold:

1. **No gameplay state.** No `isPersistant` field that changes in flight. The server does not load or save stock module state, and *quickload reuses the live part tree* (D6): a kept module would carry its post-save state across the load. This is the architecture's rule for modules ("renders from current state, never from transitions") applied to stock code.
2. **No resources.** No `RequestResource`, no `resHandler`.
3. **No player controls.** No `KSPEvent`, `KSPAction` or `guiActive` field (no PAW controls).
4. **No lookup of a stripped module** by type or index, unless the Nova module can answer for it through the interface stock asks for.

**Nova owns all gameplay state** (decision 4). The keep-list is a constant in the client: a module's *class* is kept or not, independent of the part.

The verdicts, checked against the decompiled source (counts of `[KSPEvent]`, `[KSPAction]`, `guiActive` fields, `isPersistant = true`, and resource calls in each class):

| Module | Events | Actions | PAW fields | Persistent | Resource calls | Verdict |
|---|---:|---:|---:|---:|---:|---|
| `ModuleLiftingSurface` | 0 | 0 | 0 | 0 | 0 | **Strip.** Lift, body lift included, is the server's aerodynamic model's (`architecture.md` D27, D28, §5.8). |
| `ModuleAnimateHeat` | 0 | 0 | 0 | 0 | 0 | **Keep.** Reads `Part.temperature`, which the client sets from the server's heating (architecture D27). |
| `ModuleConductionMultiplier` | 0 | 0 | 0 | 0 | 0 | **Keep**, as data: a conduction constant KSP reports for the server's heating (architecture D27). |
| `FXModuleLookAtConstraint`, `FXModuleConstrainPosition` | 0 | 0 | 0 | 0 | 0 | **Keep.** Model rigging: without them leg pistons and gimbal actuators detach visually. |
| `ModuleMirrorPlacement` | 0 | 0 | 0 | 0 | 0 | **Keep.** Editor only. |
| `ModuleDragModifier` | 0 | 0 | 0 | 0 | 0 | **Strip.** It modifies drag cubes, which are not used. |
| `ModuleWheelBogey`, `ModuleWheelLock` | 0 | 0 | 0 | 0 | 0 | **Keep**, but they find the wheel base and deployment by module index. |
| `ModuleCargoBay` | 0 | 0 | 0 | 0 | 0 | **Keep**, but it finds its doors at `DeployModuleIndex` and expects an `IScalarModule` there. |
| `ModuleWheelBase` | 1 | 1 | 0 | 4 | 0 | **Keep, scrubbed.** The wheel collider is not worth reimplementing. Its event and action (auto-friction) are disabled; its persistent fields are settings, not flight state. |
| `ModuleWheelSuspension` | 1 | 0 | 2 | 6 | 0 | **Keep, scrubbed.** Same. Spring/damper tweakables become definition constants. |
| `FlagDecal`, `FlagDecalBackground` | 2–3 | 0 | 0–5 | 2–4 | 0 | **Keep, scrubbed.** The flag URL is a setting; the mirror/size toggles are editor options that become craft data if anyone wants them. |
| `ModuleColorChanger` | 1 | 1 | 0 | 1 | 0 | **Keep only as a slave.** On every stock part it is driven by another module (`ModuleLight`, `ModuleAblator`, an animation) through `IScalarModule`; standing alone its toggle is a player control. Keep where the Nova module drives it, strip its event. |
| `ModulePhysicMaterial` | 1 | 0 | 0 | 6 | 0 | **Keep, scrubbed** (the grip pads). The material choice is an editor option: fixed to the default, or craft data. |
| `ModuleSurfaceFX` | 0 | 0 | 0 | 0 | 0 | Classified KSP-side, but **keepable**: it asks `part.Modules[thrustProviderModuleIndex]` for `IThrustProvider`. If the Nova module implements that and sits at that index, it works unchanged. |
| `FXModuleAnimateThrottle` | 0 | 0 | 0 | 1 | 0 | Likewise keepable through `IEngineStatus`. |
| `FXModuleAnimateRCS` | 0 | 0 | 0 | 0 | 0 | Not keepable: it wants a `ModuleRCS` by type. Reimplemented (it is small). |
| `ModulePartVariants` | 0 | 0 | 0 | 1 | 0 | Classified KSP-side (`variants`): kept as the *mechanism* that swaps meshes, textures and nodes; the choice is the server's. |

The ones that must not be kept: `ModuleControlSurface` has 14 actions, 6 PAW fields and 10 persistent fields; `ModuleParachute` 4 events, 2 actions, 6 persistent; `ModuleWheelMotor` 4 actions, 5 persistent and resource calls; `ModuleLight` 6 events, 12 persistent and resource calls.

**Module indices.** Stock modules find each other by position in the part's module list (`ModuleCargoBay.DeployModuleIndex`, `ModuleSurfaceFX.thrustProviderModuleIndex`, the wheel submodules' `baseModuleIndex`, …). Stripping changes every position.

**Taking a part over, with a keep-list:**

1. `SimulatedPart` (the server's answer to `ReportInstall`) tells the client what a part is; it needs nothing more for this.
2. Walk the prefab's modules in order. Remove the ones not on the list. **Put the Nova module at the index of the first removed module that others refer to** (engine, door animation, wheel deployment) rather than at the end, or add inert placeholder modules to preserve positions; then rewrite the kept modules' index fields. Preserving positions is simpler and is what stock's own configs assume (§11, question 22).
3. For each kept module, clear `Events`, `Actions` and `Fields[...].guiActive/guiActiveEditor`: a generic scrub, not per module.
4. `prefab.Resources.Clear()` stays. A kept module that asked for a resource would fail safe (it gets nothing), but none on the list does.
5. The Nova module implements the interfaces stock's kept modules ask for: `IThrustProvider`, `IEngineStatus` (engines), `IScalarModule` (doors, lights, anything animated), `IPartMassModifier`.

**Risks.** A module that looks stateless and is not (state in private fields rebuilt in `OnStart` is fine; state changed by physics and never reset breaks tree reuse). Stock modules that subscribe to `GameEvents` and act on staging or docking. `OnStart` ordering between a kept module and the Nova module. A mod's own modules on a stock part (ReStock's `ModuleRestockConstraints`, `ModuleRestockDepthMask`, …) are a keep-list question too.

### 8.4 Dropped

| What goes | What replaces it |
|---|---|
| Stock science (`ModuleScienceExperiment`, containers, lab, converter, sensors, robot arms) | Nova science (decision 6; roadmap milestone 8). The old design had a data store, the goo canister (samples with mass, exposure by opening) and the thermometer (atmospheric profile, long-term study). Every other experiment part needs a Nova instrument designed for it; pods lose crew reports and storage with no loss of function. |
| CommNet (`ModuleDataTransmitter`, `ModuleProbeControlPoint`, `ModuleKerbNetAccess`) | Nova comms: transmit power, gain, rate and reference distance per antenna, links allocated at world level (solver spec §5). Every stock command part carries a `ModuleDataTransmitter` of its own; the old design gave every command part a default antenna the same way. KerbNet is dropped (decision 7). |
| Crossfeed toggles (`ModuleToggleCrossfeed`; `fuelCrossFeed = False`) | D8: reach from staging, with feed marks. Nothing per part. |
| Fuel lines (`CModuleFuelLine`) | D8: no fuel lines. The `fuelLine` part is hidden from the editor. |
| Contract hooks (`ModuleTestSubject`), experience (`ModuleTripLogger`, `ModuleExperienceManagement`) | Career state is the server's (D7). Nothing per part. |
| PAW readouts (`ModuleOverheatDisplay`, `ModuleEnviroSensor`'s display) | Topics and the UI. |

### 8.5 Undecided, or deferred

Each of these is a question of scope or of where a boundary falls, not of technique:

- **`ModuleAblator` (heat shields).** Stock computes ablation from skin temperature and subtracts Ablator, which is a resource. Skin temperature, re-entry heating and the airflow behind them are the server's (architecture D27), so ablation is the server's as well: Ablator is a store the server owns and its heating drains. The module is not kept. §11, question 16.
- **ISRU** (drills, converters, scanners): deferred (decision 7). As stock models it: Ore everywhere, a drill, one converter with four recipes, scanners that gate a map overlay, core heat that sets efficiency. Converters are ordinary processes. Everything else (a resource map per body, scanning, asteroid mining) is a game-design question.
- **Inventories and EVA construction** (`ModuleInventoryPart`, `ModuleCargoPart`, ground parts): deferred (decision 7). Stock 1.11+ lets a kerbal carry parts and build with them. In Nova terms stored parts are mass in a container and construction is a structure change made in flight by the client. Deployed science (Breaking Ground) depends on it.
- **Deployed science**, **asteroids and comets** (the Sentinel, and the asteroid and comet body parts), **fireworks**, **`FlagSite`** (planted flags are vessels in stock): scope; asteroids, fireworks and flags are deferred (decision 7).

Deferred parts are hidden (decision 7).

## 9. The definition format

### 9.1 What it states

Beyond mass, tanks, batteries, engines, decouplers, command, generators, solar panels and fuel cells, the format states everything of the old design's data, documented in the head of `server/nova-server/src/defs.rs`:

| Key | For |
|---|---|
| `[tank_volume]`: `volume_l`, `max_rate_l_per_s`, `holds`, `fixed_contents` | A tank volume the craft divides (§5), checked against the `[[tank]]`s and their insulation. `fixed_contents = true` declares a tank built for what its `[[tank]]`s list (a solid motor's grain, a monopropellant or xenon tank): in the editor it holds that from the start and is never loaded for an engine. Without it a tank joins a craft empty (`design/tanks.md` TANK-29). |
| `[kerbal]`: `mass_kg` | What one seated kerbal adds to their part (`data/Crew/kerbal.toml`, one file). |
| `[[resource]]`: `abbreviation`, `boiloff_per_day`, `boiling_point_k`, `latent_heat_j_per_kg`, `coolant` (`specific_heat_j_per_kg_k`, `swing_k`, `evaporation_j_per_kg`) | What it is called for short, and how it boils off. `coolant` marks the one resource that is the coolant (`design/thermal.md` THERM-7): what warms it, from cold to all warm, and what a kilogram takes with it when evaporated. No engine, RCS or fuel cell can burn it. |
| `[engine]`: `class`, `chemistry`, `[engine.gimbal]` (`range_deg`, `transform`) | The old `engineClass` (a label: `booster`, `sustainer`, `vacuum`, `ionic`), the `novaChemistry` tag, `gimbalRange` and the inherited `gimbalTransformName`. |
| `[ion_engine]` | The old ion-thruster model, whole. |
| `[rcs]`, `[reaction_wheel]`, `[probe]` | Attitude hardware, the probe's stored-command ledger and SAS level. |
| `[[seat]]`: `console`, `remote_command_bytes_per_s` | A crewed part's seats, in order (a seat is addressed by its index). `console` is what the seat faces: `flight` (Flight Controls), `engineering` (an Engineering Console, `design/crew.md` CREW-12) or `remote` (a Remote Console, which must give the `remote_command_bytes_per_s` a pilot there generates, `design/command.md` CMD-9; no other seat may); absent, a plain seat. A part without `[[seat]]` tables has no seats. |
| `[battery] max_rate_w`, `[load] test_power_w` | The battery's rate limit; the command module's test load, a debugging aid and not a player feature. |
| `[solar]`: `tracking`, `sun_transform`, `deploy_animation`, `retractable` | Deployable and tracking panels. |
| `[rtg]` | The old RTG: decay and heat. |
| `[fuel_cell]`: `waste_heat_w`, `manifold_l`, `manifold_refill_l_per_s`, `start_below`, `stop_above` | The heat it gives off at full output (`design/power.md` POW-14): with `power_w`, the energy of the hydrogen it burns. The old cell's internal reactant buffer; its start and stop thresholds (start below 20 % charge, stop above 80 %), which were code in the old design and are data. |
| `[decoupler]`: `explosive_node`, `[[decoupler.crossfeed]]` | Which joint goes; the old per-decoupler crossfeed list, which D8 replaces. |
| `[antenna]`, `[docking_port]`, `[data_storage]`, `[light]`, `[thermometer]`, `[mystery_goo]` | One table per old module. |
| `[radiator]`: `vacuum_cooling_w`, `atm_cooling_w`, `power_per_cooling_w`, `deploy_animation`, `faces` | What it rejects in vacuum and in one atmosphere, and its pump's draw per watt rejected (`design/thermal.md` THERM-2). One that unfolds names its `deploy_animation`; a fixed one says how many broad `faces` it has: 1, a flat panel that rejects from its outward face, or 2, a fin. |
| `[evaporator]`: `cooling_w` | The heat it takes off the bus by boiling coolant overboard (`design/thermal.md` THERM-8). It draws no power. |
| `[landing_leg]` | What a leg is beyond its model (`design/landing-legs.md`): its motor (`motor_power_w`, `deploy_s`, `lift_n`), its suspension (`travel_m`, `preload_n`, `spring_n_per_m`, `damping_in_n_s_per_m`, `damping_out_n_s_per_m`) and its stop (`strength_n`, `stop_m`). Where its strut and foot are is the model's, and KSP's report. |
| `[effects]` | The Waterfall plume template the old patches named. |
| `stand_in` | Marks a provisional value. |
| `[wing]`: `span_m`, `root_chord_m`, `tip_chord_m`, `sweep_deg`, `incidence_deg`, `thickness_ratio`, `root_offset_m`, `max_load_pa`, `[wing.control]` (`chord_fraction`, `range_deg`, `flap_positions_deg`, `spoiler`) | A lifting panel: wings, fins, control surfaces (`design/aero.md` AERO-10 to AERO-13). The panel lies in the part's X–Y plane, its span along the part's −X from the root chord's middle (`root_offset_m`, default the part's origin), its leading edge toward +Y; the sweep is of the quarter-chord line, a tip chord of zero is a pointed tip. The section's thickness is stated and not used: the wing model has a fixed 4.8 % section. `max_load_pa` is the aerodynamic load per area of wing it breaks at (AERO-17); `[wing.control]` the moving share of the panel, a flap's settings and whether it is a spoiler. |
| `[parachute]`: `min_pressure_atm`, `deploy_altitude_m`, `canopy_area_m2`, `drag_coefficient`, `semi_deployed_fraction`, `deploy_s`, `max_deploy_q_pa`, `semi_animation`, `full_animation`, `canopy_transform` | A parachute (AERO-16): it opens to `semi_deployed_fraction` of its full drag in air at `min_pressure_atm` or more, and fully below `deploy_altitude_m` above the ground or the sea beneath it, each over `deploy_s`; deployed above `max_deploy_q_pa` of dynamic pressure it tears (AERO-17). The animations and the transform are what KSP poses to draw the canopy, by these names only where its part has no `ModuleParachute` to name them: a mod that replaces the model replaces the names there. |
| `[aero]`: `max_force_n` | Any part's aerodynamic strength (AERO-17). |
| `[structure]`: `breaking_force_kn`, `breaking_torque_knm`, `crash_tolerance_m_s` | Every part's: the least its joints stand against force and against torque (stock's `breakingForce` and `breakingTorque`, in kN and kN·m as KSP reads them), and the fastest contact it survives (stock's `crashTolerance`, m/s). Required: a definition without it is refused (`architecture.md` D34). |
| `[shape]`: `kind`, and per dimension `{ min, max, default }` | A procedural part: one whose dimensions the player sets in the editor (`design/payloads.md` PAY-3, PAY-7). `kind` is `payload` (`diameter_m`, `length_m`, `top_taper_fraction`, `top_taper_end_fraction`, `bottom_taper_fraction`, `bottom_taper_end_fraction`, `mass_kg`) or `adapter` (`diameter_m`); every dimension of the kind is required. A taper's length is a fraction (at most half) of the part's length and its end diameter a fraction of its diameter, so no dimension can contradict another. The dimensions a craft gives the part are its configuration; from them the server works out the part's attach nodes, its body and its mass (a Payload's mass is its `mass_kg`). |

### 9.2 Proposed additions

Proposed, not decided. One file is shown with every proposal at once; the numbers in the new tables are illustrative, the counts in the comments are of stock's configs. Where §9.1 already has a table under another name (`[engine.gimbal]`, `[rcs]`, `[reaction_wheel]`, `[[seat]]`, `explosive_node`, the solar attributes), the §9.1 form is the one in force and what remains proposed is the rest: per-engine tables and modes, pressure and velocity curves, throttle limits, alternators, tanks that start part-full or are private to their part, intakes, the command table, deployables as things of their own, lights' attributes, variants, career data.

```toml
part = "liquidEngine2.v2"
dry_mass_kg = 1500
physicsless = false               # NEW? See below.

# NEW: career data, or leave it in KSP's config (owner, §11).
[career]
tech = "generalRocketry"
entry_cost = 3200
cost = 1200

# CHANGED: `[engine]` becomes `[[engine]]`. One entry per stock engine module;
# `mode` groups entries of which one runs at a time (MultiModeEngine).
[[engine]]
id = "main"                       # NEW. Names the engine for FX, gimbal, modes.
mode = "primary"                  # NEW, optional. (2 parts)
thrust_n = 215000                 # at full throttle, in vacuum
isp_curve = [[0, 320], [1, 250], [6, 0.001]]   # NEW, replaces isp_s: [pressure atm, Isp s]. (39 of 46 engines differ at 1 atm)
thrust_transform = "thrustTransform"
throttle_locked = false           # NEW. (12)
allow_shutdown = true             # NEW. (11 cannot)
spool_up_per_s = 0                # NEW. Throttle slew; a ramp trajectory. (16)
alternator_w = 6000               # NEW. Electrical output at full thrust. (24 alternators)
power_w = 0                       # NEW. Electrical input at full thrust (ion: 1 engine).
velocity_curve = []               # NEW. [Mach, thrust multiplier]; jets. (7 with velCurve/atmCurve)
density_curve = []                # NEW. [air density fraction, thrust multiplier]; jets.
air_kg_per_s = 0                  # NEW. Intake air at full thrust; jets (replaces an IntakeAir propellant).

[[engine.propellant]]
resource = "LiquidFuel"
ratio = 0.9

[engine.gimbal]                   # NEW. (26 gimbal modules, none with per-axis ranges; one part has two)
range_deg = 3
transform = "Gimbal"
response_deg_per_s = 0            # optional

[[tank]]
resource = "SolidFuel"
capacity_l = 140
initial_l = 140                   # NEW, optional; default full. (6 parts start empty: 3 ore tanks, 3 wings)
private = true                    # NEW. Feeds only this part; no stage node, no transfer. (12 boosters; Ablator if it is a tank)

[intake]                          # NEW. (12 parts)
area_m2 = 0.006
transform = "Intake"

[rcs]                             # NEW. (7 modules)
thrust_n = 1000                   # per nozzle
isp_curve = [[0, 240], [1, 100]]
thruster_transform = "RCSthruster"
[[rcs.propellant]]
resource = "MonoPropellant"
ratio = 1

[reaction_wheel]                  # NEW. (22)
torque_nm = [5000, 5000, 5000]    # pitch, yaw, roll
power_w = 240                     # at full torque on all axes

[command]                         # CHANGED from `command = true`.
minimum_crew = 0                  # (15 crewed, 12 uncrewed)
sas_level = 1                     # 0..3 (ModuleSAS.SASServiceLevel); absent = none
hibernation_factor = 0.01         # optional
control_points = ["forward", "reverse"]   # names of transforms / orientations

[decoupler]
ejection_impulse_ns = 1000
explosive_node = "top"            # NEW. Which joint goes. (13 are not `top`; radial ones use `srf`)
both_sides = false                # NEW. Separators. (12)

[deploy]                          # NEW. One per deployable thing; referenced by name.
name = "panels"
animation = "solarpanels"
seconds = 5
retractable = true
starts_deployed = false

[solar]
power_w = 1640
tracking = true                   # NEW. (9 panels unfold or track)
pivot = "sunPivot"
deploy = "panels"                 # gated by a [deploy]

[light]                           # NEW. (ModuleLight is on 14 parts)
power_w = 40

[[variant]]                       # NEW. Only variants that change simulation facts. (12 change mass, 7 cost)
name = "Bare"
dry_mass_kg = -100                # delta, as stock states it
cost = -50
```

### 9.3 Deliberately not in the format

- **Attach nodes** stay out of part files (D20): KSP reports them. Many parts take nodes from model transforms, variants or modules, not from the config alone. A procedural part's nodes are worked out by the server from its `[shape]` and its dimensions, not written down.
- **Drag cubes and a part's shape.** Drag cubes are stock's and are not used. A part's shape is KSP's model, read from its files as KSP assembles it (`architecture.md` §5.8), never written down.
- **`physicsless`.** Parts with `PhysicsSignificance = 1` get no rigid body from KSP, which adds their mass to the parent. The server states each part's mass through `IPartMassModifier`; if stock does not move a physicsless part's Nova-stated mass to its parent correctly, the server needs the flag to fold the mass in itself (§11, question 21).
- **Crossfeed, `fuelCrossFeed`**: replaced by staging-derived reach (D8).
- **Temperature limits** (`maxTemp`, `skinMaxTemp`) stay in the `PART` config: KSP reports them and the server's heating reads them (architecture D27).

## 10. Decisions

Decided by the owner, 2026-12-10:

| # | Decision |
|---|---|
| 1 | **No part has an identity in Nova unless it has been explicitly designed.** A definition is checked in and hand-owned. Nothing is generated into `data/`; there is no default rule that gives an undesigned part propellants or a mass, and no fallback: a stock part with no definition is not a Nova part (not simulated, not launchable). The census generator, which restates stock's own configs, is an analysis aid whose output stays under `target/`. |
| 2 | **Nova's old design for stock parts is kept**, not replaced by stock's numbers: SI units (kg, N, J, W, litres); realistic-ish, gamer-friendly propellants and mixture ratios (kerolox, hydrolox, methalox, hypergolics, solids, xenon, hydrazine monopropellant); stock tanks converted to volumes with default contents (§5), such that a stock tank and engine have roughly the delta-v in Nova that they have in stock, with leeway for round propellant fractions (§6). |
| 3 | **Definition files are checked in**, not generated at build. `data/Parts` is edited by hand. |
| 4 | **Stateless stock modules may stay** on a taken-over prefab (the keep-list, §8.3). **Nova owns all gameplay state.** |
| 5 | **Driven systems are not "stock, driven".** For wheels and rovers the player's inputs go to the server, which models the physical response; SAS and attitude control live on the server. A stock module is not kept running under Nova's control with its PAW scrubbed. (This overrides the earlier recommendation to drive stock's control-surface, wheel and parachute modules; the parts of §8.2 and §8.5 that lean on it for control surfaces and wheels need revisiting; the parachute's has been, by `design/aero.md` AERO-16.) |
| 6 | **KSP's science system is discarded entirely.** Parts are physical instruments which over time may support a variety of experiments. What is built first is the physical model of the environment at the spacecraft (for example the temperature where it is), not experiments. |
| 7 | **Inventories and EVA construction, ISRU, asteroids, fireworks and flags will all be redone later**: deferred, and their parts hidden. **KerbNet is dropped.** |
| 8 | **Crewed pods: lay the foundation now.** A crewed pod counts as supported before life support exists. |
| 9 | **Hydrogen is working as intended.** A hydrolox stage on stock-sized tanks has about 40 % less delta-v than in stock (§6): hydrogen stages need bigger tanks. Nothing is resized for it. |
| 10 | **The old nuclear engine is dropped entirely.** Nova will design its own nuclear thruster later, more immersive and technically founded, "not just magically throw hydrogen out the back for high-dV thrust". The LV-N and ReStock Plus's Cherenkov have no definition; there is no `[nuclear_engine]` table and no `ntr-lh2` mixture in the format. (The old C# model remains in `legacy/Nova.Core`, and the old patches in git history, like the rest of the old design.) |
| 11 | **Scaling errors in the old data are corrected**, each noted in the definition it changes (§7); design choices are not touched (mixture ratios, Isp, thrust, and the hypergolic, solid and ion delta-v differences of §6 stand). |
| 12 | **ModuleManager is fine and will be needed**: Nova runs alongside it, since other mods (ReStock among them) load through it. What stays true is D20: Nova does not use ModuleManager for its *own* data, which is its TOML files, and Nova's design must not depend on ModuleManager patches of its own. The consequence for where the server gets facts about parts is §2. |

## 11. Open questions

| # | Question | Recommendation |
|---|---|---|
| 13 | **What the old data left half-done**: stock propellant left on pods and probes, the OKTO2's missing antenna and battery, default tank contents that only kerolox can burn. The findings are listed in the census (`tools/stock-census/README.md`, "Left half-done"). | Design decisions, one file each. |
| 14 | **The pod and core batteries** (§7): were the old per-class sizes deliberate? | Yes, by the old repository's commits (§7). |
| 15 | **The parts the old design removed** (§1): still removed? | Hide them in the client until jets and separators have a design. |
| 16 | **Ablator.** Server store drained by a client report, or KSP-side part state the server only saves? | Neither: a server store drained by the server's own re-entry heating (architecture D27). |
| 17 | **Parachute drag**: *answered* by `design/aero.md` AERO-16: the canopy's area and drag coefficient in the definition, in the server's aerodynamic model; deployment state and timing on the server. | – |
| 18 | **Career data** (`TechRequired`, `entryCost`, `cost`). Server definitions, or reported by KSP? | Reported by KSP (§2) until Nova has its own tech tree. |
| 19 | **ReStock Plus definitions on an install without it**: each is a "part not loaded" warning. | Downgrade "part not loaded" from a warning for definitions under a directory named for a mod that is not installed, or ship them apart. |
| 20 | **Variants with `ModulePartVariants` stripped.** Parts that switch model objects by variant (the Swivel's shroud, truss mount and bare variants among them) may show every variant at once if the prefab is left with every object active. | – (§8.3 keeps `ModulePartVariants` as the mechanism that swaps meshes.) |
| 21 | **Physicsless parts**: does stock move a physicsless part's Nova-stated mass to its parent? | If not, add `physicsless` to the format and fold the mass in on the server (§9.3). |
| 22 | **Module indices**: rewriting kept modules' index fields, or placeholders that preserve positions? | Preserve positions (§8.3). |
| 23 | **Part-on-part shadowing of solar panels.** Stock raycasts each frame; the server cannot. Should the client report an exposure fraction, or is shadowing dropped? | – (it needs a look at what the client-side raycast costs) |
| 24 | **Extracted attach nodes**: which parts do they cover? They are what a server with no KSP stacks a craft from (`architecture.md` §5.6). | – |
| 25 | **The two deprecated stock parts**, `HighGainAntenna5` and `Size2LFB`: keep their definitions? | Both are defined. |
