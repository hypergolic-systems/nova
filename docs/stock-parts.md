# Stock parts: what Nova is missing

Status: **analysis, with the owner's decisions of 2026-12-10 recorded in §11.** It complements [`architecture.md`](architecture.md) (D7, D8, D10, D20, §5.6, §12) and [`solver-spec.md`](solver-spec.md).

**The rule (§11, decision 1): no part has an identity in Nova unless it has been explicitly designed.** A part's definition (`data/Parts`) is checked in and hand-owned; nothing is generated into `data/`. A stock part with no definition is not a Nova part: the server does not simulate it and it cannot be launched. The definitions that exist are Nova's old design for stock's and ReStock Plus's parts, ported from its ModuleManager patches (`configs/overrides`): SI units, real propellants, tanks as volumes.

When the server takes a part over, the client strips *every* stock module and resource from its prefab and attaches one stateless Nova module (`mod/Nova.Client/Install.cs`), so whatever stock did that Nova does not replace stops existing on that part. This document counts what stock's parts are made of, says what Nova must do about each stock module, says which parts have a design and how much of it the server simulates, and orders the work.

## How to regenerate

Every table between a pair of `census:NAME` HTML comment markers is written by `crates/stock-census` from the stock configs and from `data/`. Do not edit them by hand.

```
just stock-census                              # needs $KSP_GAMEDATA or ./game/GameData
just stock-census --gamedata ~/games/KSP/GameData
just stock-census --with keep,defs,srb         # "how many parts' stock behaviour is covered if we build these?"
just port-parts --check                        # data/Parts is what the converter writes from configs/overrides
RESTOCK_GAMEDATA=~/games/KSP-restock/GameData just port-parts --check   # ... ReStock Plus's parts included
```

It reads every `.cfg` KSP would load (through `crates/ksp-cfg`), Nova's definitions (through the server's own reader), and the old design's patches, and writes:

| Output (under `target/stock-census/`) | What |
|---|---|
| `parts.json` | Every part: category, expansion, mass, cost, tech, crew, attach-node source, variants, every `RESOURCE`, every `MODULE` node in full, its needs, the milestone at which its stock behaviour is covered |
| `parts.csv`, `modules.csv`, `resources.csv`, `engines.csv` | The same, flat |
| `tables.md` | Every table of this document |
| `port-report.md` | What the converter noticed in the old design's data (§10); written by `just port-parts` |
| `generated/complete/`, `generated/functional/`, `generated/Resources/` | Draft definitions restating *stock's* configs (§9). **An analysis aid only**: scratch output that nothing reads and that is never copied into `data/` |

The judgement in this document is data in `crates/stock-census/src/matrix.rs`: one row per stock module (classification, work item, when it blocks a part), the work items with sizes, and the milestones. Change a judgement there and re-run; every count follows. The prose around the tables is hand-written and quotes only numbers the tables contain.

`just port-parts` is how `data/Parts` was first written: `crates/stock-census/src/port.rs` reads `configs/overrides/**` and writes one definition per part. Stock's parts are read from the KSP install; ReStock Plus's from an install that has it, named by `$RESTOCK_GAMEDATA` or `--restock` (a GameData directory holding `ReStockPlus`, such as one made with CKAN: §13). Without one, `data/Parts/Restock` is neither rewritten nor checked. Where the port departs from the old patches it does so through two tables in `port.rs`, each entry with its reason: `DROPPED` (designs not carried over) and `CORRECTIONS` (scaling errors corrected; §10.1). The files are hand-owned from here on. A test holds each to what the converter writes until its first line is changed to start `# Hand-ported`, which says "this file has left the old patch behind"; the converter then leaves it alone.

## 1. Headline

<!-- census:summary -->
| | Count |
|---|---:|
| `.cfg` files read | 677 |
| Parts KSP loads (distinct names) | 483 |
| … offered to the player (a category, not `TechHidden`) | 461 |
| … not offered (kerbals, flag, asteroid, comet, parts hidden from the tech tree) | 22 |
| Distinct stock modules named by those parts | 119 |
| Player parts with no `MODULE` at all | 22 |
| Stock parts with a designed Nova definition (`data/Parts/Stock`; §1.1) | 146 |
| *Analysis only:* player parts whose every blocking stock behaviour the server already has | 165 |
| *Analysis only:* player parts whose stock config the generator can restate *completely* in the simulated subset of the schema | 61 |
| *Analysis only:* … *functionally* (losses listed in the draft) | 118 |
| *Analysis only:* … not restatable | 282 |
<!-- /census:summary -->

The four *analysis only* rows are about **stock's behaviour, not about Nova parts**: how many parts' stock configs fall inside what the server can already do, or could be restated by the generator of §9. They size the work items of §5 and §6. They are not a plan to generate definitions, and none of those parts is a Nova part because of them.

### 1.1 The designed set

<!-- census:designed -->
| | Count |
|---|---:|
| Patch files of the old design (`configs/overrides`) | 254 |
| Parts with a designed Nova definition (`data/Parts`) | 223 |
| … stock parts (`data/Parts/Stock`) | 146 |
| …… offered to the player, of 461 | 144 |
| …… not offered (`HighGainAntenna5`, `Size2LFB`) | 2 |
| … ReStock Plus parts (`data/Parts/Restock`) | 77 |
| Of the 144 player stock parts with a design: everything in the definition is simulated today | 0 |
| … every component is simulated; some attributes are declared and unused | 78 |
| … at least one component is declared and inert | 66 |
| Player stock parts the old design removed from the game (`!PART`) | 16 |
| Player stock parts with no design: not Nova parts (the backlog) | 301 |
<!-- /census:designed -->

Of the 461 parts stock offers the player, **144 have a Nova design**, 16 were removed from the game by the old design, and **301 have none**: they are the backlog for the owner to design (§1.3). Two more designed stock parts are not offered to the player (`HighGainAntenna5`, the old model of the HG-5; `Size2LFB`, the old Twin-Boar). 77 further definitions are for ReStock Plus parts; they are kept apart in `data/Parts/Restock`, and on an install without ReStock Plus the server warns once for each and does not use it.

"Everything in the definition is simulated" is **0**, because every ported definition declares at least one thing the server does not act on yet, if only a battery's rate limit or a tank's volume. The useful split is the next two rows: **78** player parts have every *component* simulated (tanks, engines, batteries, decouplers, the two fuel cells, the fixed solar panel, the RTG as a constant generator) and only attributes unused; **66** carry at least one component that is inert.

<!-- census:designed-categories -->
| Category | Player parts | Designed | … all simulated | … unused attributes only | … inert components | Removed by the old design | No design |
|---|---:|---:|---:|---:|---:|---:|---:|
| Aero | 69 | 0 | 0 | 0 | 0 | 0 | 69 |
| Cargo | 20 | 0 | 0 | 0 | 0 | 0 | 20 |
| Communication | 9 | 9 | 0 | 0 | 9 | 0 | 0 |
| Control | 9 | 8 | 0 | 0 | 8 | 0 | 1 |
| Coupling | 30 | 13 | 0 | 7 | 6 | 4 | 13 |
| Electrical | 19 | 16 | 0 | 9 | 7 | 0 | 3 |
| Engine | 42 | 27 | 0 | 25 | 2 | 6 | 9 |
| FuelTank | 55 | 29 | 0 | 29 | 0 | 3 | 23 |
| Ground | 14 | 3 | 0 | 0 | 3 | 0 | 11 |
| Payload | 16 | 0 | 0 | 0 | 0 | 0 | 16 |
| Pods | 28 | 22 | 0 | 0 | 22 | 0 | 6 |
| Propulsion | 16 | 8 | 0 | 8 | 0 | 3 | 5 |
| Robotics | 22 | 0 | 0 | 0 | 0 | 0 | 22 |
| Science | 17 | 2 | 0 | 0 | 2 | 0 | 15 |
| Structural | 51 | 0 | 0 | 0 | 0 | 0 | 51 |
| Thermal | 12 | 6 | 0 | 0 | 6 | 0 | 6 |
| Utility | 32 | 1 | 0 | 0 | 1 | 0 | 31 |
| **All** | **461** | **144** | **0** | **78** | **66** | **16** | **301** |
<!-- /census:designed-categories -->

No part of the airframe has a design: no wing, fin, nose cone, adapter without propellant, strut, truss, fairing, bay or wheel. The old design covered what its simulation covered (propulsion, power, command, comms, a little science and thermal) and left structure to stock.

### 1.2 Declared, not simulated

The definition format (`crates/nova-server/src/defs.rs`) states everything that is designed about a part. What the server does not act on yet is still read and checked as strictly as the rest, and kept as written: a whole component is **inert** (the part loads and flies without it), an attribute of a simulated component is **unused**. The lists are `INERT_COMPONENTS` and `UNUSED_ATTRIBUTES` in `defs.rs`; when the server learns one, it leaves the list and the files do not change.

<!-- census:inert -->
| Declared, not simulated | Stock parts | ReStock Plus parts | Stock parts carrying it |
|---|---:|---:|---|
| **inert** `[probe]` | 1 | 0 | `probeCoreOcto2.v2` |
| **inert** `[reaction_wheel]` | 21 | 6 | `HECS2.ProbeCore`, `Mark1Cockpit`, `Mark2Cockpit`, `MpoProbe`, `MtmStage`, `advSasModule`, `asasmodule1-2`, `cupola`, `landerCabinSmall`, `mk1-3pod`, `mk1pod.v2`, `mk2Cockpit.Inline`, `mk2Cockpit.Standard`, `mk2DroneCore`, `mk2LanderCabin.v2`, `mk3Cockpit.Shuttle`, `probeCoreHex.v2`, `probeCoreOcto.v2`, `probeStackLarge`, `probeStackSmall`, `sasModule` |
| **inert** `[rcs]` | 6 | 12 | `RCSBlock.v2`, `RCSLinearSmall`, `RCSblock.01.small`, `linearRcs`, `mk1-3pod`, `vernierEngine` |
| **inert** `[ion_engine]` | 1 | 0 | `ionEngine` |
| **inert** `[antenna]` | 31 | 11 | `HECS2.ProbeCore`, `HighGainAntenna`, `HighGainAntenna5`, `HighGainAntenna5.v2`, `Mark1Cockpit`, `Mark2Cockpit`, `MpoProbe`, `MtmStage`, `RelayAntenna100`, `RelayAntenna5`, `RelayAntenna50`, `SurfAntenna`, `commDish`, `cupola`, `landerCabinSmall`, `longAntenna`, `mediumDishAntenna`, `mk1-3pod`, `mk1pod.v2`, `mk2Cockpit.Inline`, `mk2Cockpit.Standard`, `mk2DroneCore`, `mk2LanderCabin.v2`, `mk3Cockpit.Shuttle`, `probeCoreCube`, `probeCoreHex.v2`, `probeCoreOcto.v2`, `probeCoreSphere.v2`, `probeStackLarge`, `probeStackSmall`, `roverBody.v2` |
| **inert** `[docking_port]` | 6 | 2 | `dockingPort1`, `dockingPort2`, `dockingPort3`, `dockingPortLarge`, `dockingPortLateral`, `mk2DockingPort` |
| **inert** `[data_storage]` | 8 | 0 | `HECS2.ProbeCore`, `mk1pod.v2`, `probeCoreCube`, `probeCoreHex.v2`, `probeCoreOcto.v2`, `probeCoreOcto2.v2`, `probeCoreSphere.v2`, `probeStackSmall` |
| **inert** `[light]` | 1 | 0 | `spotLight1.v2` |
| **inert** `[thermometer]` | 1 | 0 | `sensorThermometer` |
| **inert** `[mystery_goo]` | 1 | 0 | `GooExperiment` |
| **inert** `[landing_leg]` | 3 | 0 | `landingLeg1-2`, `landingLeg1`, `miniLandingLeg` |
| **inert** `[radiator]` | 6 | 0 | `foldingRadLarge`, `foldingRadMed`, `foldingRadSmall`, `radPanelEdge`, `radPanelLg`, `radPanelSm` |
| **inert** `[effects]` | 2 | 0 | `engineLargeSkipper.v2`, `ionEngine` |
| **inert** `[solar]` with a `deploy_animation` | 7 | 0 | `largeSolarPanel`, `solarPanelOX10C`, `solarPanelOX10L`, `solarPanels1`, `solarPanels2`, `solarPanels3`, `solarPanels4` |
| unused `crew_capacity` | 10 | 4 | `Mark1Cockpit`, `Mark2Cockpit`, `cupola`, `landerCabinSmall`, `mk1-3pod`, `mk1pod.v2`, `mk2Cockpit.Inline`, `mk2Cockpit.Standard`, `mk2LanderCabin.v2`, `mk3Cockpit.Shuttle` |
| unused `tank_volume` | 50 | 35 | `Clydesdale`, `MassiveBooster`, `Mite`, `RCSFuelTank`, `RCSTank1-2`, `Rockomax16.BW`, `Rockomax32.BW`, `Rockomax64.BW`, `Rockomax8BW`, `Shrimp`, `Size2LFB`, `Size2LFB.v2`, `Size3LargeTank`, `Size3MediumTank`, `Size3SmallTank`, `Thoroughbred`, `adapterMk3-Mk2`, `adapterMk3-Size2`, `adapterMk3-Size2Slant`, `adapterSize2-Mk2`, `adapterSize2-Size1`, `adapterSize2-Size1Slant`, `adapterSize3-Mk3`, `externalTankCapsule`, `externalTankRound`, `externalTankToroid`, `fuelTank.long`, `fuelTank`, `fuelTankSmall`, `fuelTankSmallFlat`, `miniFuelTank`, `mk1-3pod`, `mk1pod.v2`, `mk2FuselageLongLFO`, `mk2FuselageShortLFO`, `mk2FuselageShortMono`, `mk3FuselageLFO.100`, `mk3FuselageLFO.25`, `mk3FuselageLFO.50`, `mk3FuselageMONO`, `radialRCSTank`, `rcsTankMini`, `rcsTankRadialLong`, `sepMotor1`, `solidBooster.sm.v2`, `solidBooster.v2`, `solidBooster1-1`, `xenonTank`, `xenonTankLarge`, `xenonTankRadial` |
| unused `battery.max_rate_w` | 26 | 7 | `HECS2.ProbeCore`, `Mark1Cockpit`, `Mark2Cockpit`, `MpoProbe`, `MtmStage`, `batteryBank`, `batteryBankLarge`, `batteryBankMini`, `batteryPack`, `cupola`, `ksp.r.largeBatteryPack`, `landerCabinSmall`, `mk1-3pod`, `mk1pod.v2`, `mk2Cockpit.Inline`, `mk2Cockpit.Standard`, `mk2DroneCore`, `mk2LanderCabin.v2`, `mk3Cockpit.Shuttle`, `probeCoreCube`, `probeCoreHex.v2`, `probeCoreOcto.v2`, `probeCoreSphere.v2`, `probeStackLarge`, `probeStackSmall`, `roverBody.v2` |
| unused `load.test_power_w` | 22 | 7 | `HECS2.ProbeCore`, `Mark1Cockpit`, `Mark2Cockpit`, `MpoProbe`, `MtmStage`, `cupola`, `landerCabinSmall`, `mk1-3pod`, `mk1pod.v2`, `mk2Cockpit.Inline`, `mk2Cockpit.Standard`, `mk2DroneCore`, `mk2LanderCabin.v2`, `mk3Cockpit.Shuttle`, `probeCoreCube`, `probeCoreHex.v2`, `probeCoreOcto.v2`, `probeCoreOcto2.v2`, `probeCoreSphere.v2`, `probeStackLarge`, `probeStackSmall`, `roverBody.v2` |
| unused `solar.tracking` | 1 | 0 | `solarPanels5` |
| unused `solar.sun_transform` | 1 | 0 | `solarPanels5` |
| unused `engine.class` | 27 | 15 | `Clydesdale`, `MassiveBooster`, `Mite`, `SSME`, `Shrimp`, `Size2LFB`, `Size2LFB.v2`, `Size3AdvancedEngine`, `Size3EngineCluster`, `Thoroughbred`, `engineLargeSkipper.v2`, `liquidEngine.v2`, `liquidEngine2-2.v2`, `liquidEngine2.v2`, `liquidEngine3.v2`, `liquidEngineMainsail.v2`, `liquidEngineMini.v2`, `microEngine.v2`, `omsEngine`, `radialEngineMini.v2`, `radialLiquidEngine1-2`, `sepMotor1`, `smallRadialEngine.v2`, `solidBooster.sm.v2`, `solidBooster.v2`, `solidBooster1-1`, `toroidalAerospike` |
| unused `engine.chemistry` | 27 | 15 | `Clydesdale`, `MassiveBooster`, `Mite`, `SSME`, `Shrimp`, `Size2LFB`, `Size2LFB.v2`, `Size3AdvancedEngine`, `Size3EngineCluster`, `Thoroughbred`, `engineLargeSkipper.v2`, `liquidEngine.v2`, `liquidEngine2-2.v2`, `liquidEngine2.v2`, `liquidEngine3.v2`, `liquidEngineMainsail.v2`, `liquidEngineMini.v2`, `microEngine.v2`, `omsEngine`, `radialEngineMini.v2`, `radialLiquidEngine1-2`, `sepMotor1`, `smallRadialEngine.v2`, `solidBooster.sm.v2`, `solidBooster.v2`, `solidBooster1-1`, `toroidalAerospike` |
| unused `engine.gimbal` | 15 | 10 | `SSME`, `Size2LFB`, `Size2LFB.v2`, `Size3AdvancedEngine`, `Size3EngineCluster`, `engineLargeSkipper.v2`, `liquidEngine2-2.v2`, `liquidEngine2.v2`, `liquidEngine3.v2`, `liquidEngineMainsail.v2`, `liquidEngineMini.v2`, `omsEngine`, `radialEngineMini.v2`, `radialLiquidEngine1-2`, `smallRadialEngine.v2` |
| unused `fuel_cell.manifold_l` | 2 | 0 | `FuelCell`, `FuelCellArray` |
| unused `fuel_cell.manifold_refill_l_per_s` | 2 | 0 | `FuelCell`, `FuelCellArray` |
| unused `decoupler.explosive_node` | 7 | 7 | `Decoupler.0`, `Decoupler.1`, `Decoupler.2`, `Decoupler.3`, `radialDecoupler`, `radialDecoupler1-2`, `radialDecoupler2` |
| unused `decoupler.crossfeed` | 3 | 0 | `radialDecoupler`, `radialDecoupler1-2`, `radialDecoupler2` |
| unused `rtg.*` (all but `power_w`) | 1 | 0 | `rtg` |
<!-- /census:inert -->

Three of these change what a player sees today and are worth knowing before flying the ported parts:

- **A solar panel that unfolds is inert whole** (7 of the 8 panels). A folded panel making power would be worse than one making none.
- **The ion engine is inert**: its thrust depends on electrical power and heat rejection the server does not model, and an engine that ignored them would be free thrust.
- **`decoupler.explosive_node` is unused**: the server separates at the joint above the decoupler. That is right for `top` on a decoupler mounted the usual way and for `srf`; it is wrong for `bottom` (ReStock Plus's `restock-engine-les-2` and `restock-airlock-1`) and for a decoupler mounted upside down.

### 1.3 The backlog: stock parts with no design

<!-- census:backlog -->
| Category | No design | Parts |
|---|---:|---|
| Aero | 69 | `AdvancedCanard`, `CanardController`, `CircularIntake`, `FanShroud.01`, `FanShroud.02`, `FanShroud.03`, `IntakeRadialLong`, `MK1IntakeFuselage`, `R8winglet`, `Size.1.5.Cone`, `StandardCtrlSrf`, `airScoop`, `airbrake1`, `airlinerCtrlSrf`, `airlinerMainWing`, `airlinerTailFin`, `airplaneTail`, `airplaneTailB`, `basicFin`, `delta.small`, `deltaWing`, `elevon2`, `elevon3`, `elevon5`, `largeFanBlade`, `largeHeliBlade`, `largePropeller`, `mediumFanBlade`, `mediumHeliBlade`, `mediumPropeller`, `miniIntake`, `nacelleBody`, `noseCone`, `noseconeTiny`, `noseconeVS`, `pointyNoseConeA`, `pointyNoseConeB`, `radialEngineBody`, `ramAirIntake`, `rocketNoseCone.v3`, `rocketNoseConeSize3`, `rocketNoseConeSize4`, `shockConeIntake`, `smallCtrlSrf`, `smallFanBlade`, `smallHeliBlade`, `smallPropeller`, `standardNoseCone`, `structuralWing`, `structuralWing2`, `structuralWing3`, `structuralWing4`, `sweptWing`, `sweptWing1`, `sweptWing2`, `tailfin`, `wingConnector`, `wingConnector2`, `wingConnector3`, `wingConnector4`, `wingConnector5`, `wingShuttleDelta`, `wingShuttleElevon1`, `wingShuttleElevon2`, `wingShuttleRudder`, `wingShuttleStrake`, `wingStrake`, `winglet`, `winglet3` |
| Cargo | 20 | `CargoStorageUnit`, `ConformalStorageUnit`, `DeployedCentralStation`, `DeployedGoExOb`, `DeployedIONExp`, `DeployedRTG`, `DeployedSatDish`, `DeployedSeismicSensor`, `DeployedSolarPanel`, `DeployedWeatherStn`, `cargoContainer`, `evaChute`, `evaCylinder`, `evaJetpack`, `evaRepairKit`, `evaScienceKit`, `groundAnchor`, `groundLight1`, `groundLight2`, `smallCargoContainer` |
| Control | 1 | `avionicsNoseCone` |
| Coupling | 13 | `Decoupler.1p5`, `Decoupler.4`, `EnginePlate1p5`, `EnginePlate2`, `EnginePlate3`, `EnginePlate4`, `EnginePlate5`, `GrapplingDevice`, `InflatableAirlock`, `Separator.1p5`, `Separator.4`, `Size1p5.Strut.Decoupler`, `smallClaw` |
| Electrical | 3 | `LgRadialSolarPanel`, `solarPanelSP10C`, `solarPanelSP10L` |
| Engine | 9 | `LiquidEngineKE-1`, `LiquidEngineLV-T91`, `LiquidEngineLV-TX87`, `LiquidEngineRE-I2`, `LiquidEngineRE-J10`, `LiquidEngineRK-7`, `LiquidEngineRV-1`, `Pollux`, `nuclearEngine` |
| FuelTank | 23 | `LargeTank`, `MK1Fuselage`, `RadialOreTank`, `ReleaseValve`, `Size1p5.Monoprop`, `Size1p5.Size0.Adapter.01`, `Size1p5.Size1.Adapter.01`, `Size1p5.Size1.Adapter.02`, `Size1p5.Size2.Adapter.01`, `Size1p5.Tank.01`, `Size1p5.Tank.02`, `Size1p5.Tank.03`, `Size1p5.Tank.04`, `Size1p5.Tank.05`, `Size3.Size4.Adapter.01`, `Size3To2Adapter.v2`, `Size4.EngineAdapter.01`, `Size4.Tank.01`, `Size4.Tank.02`, `Size4.Tank.03`, `Size4.Tank.04`, `SmallTank`, `fuelLine` |
| Ground | 11 | `GearFixed`, `GearFree`, `GearLarge`, `GearMedium`, `GearSmall`, `SmallGearBay`, `roverWheel1`, `roverWheel2`, `roverWheel3`, `roverWheelM1-F`, `wheelMed` |
| Payload | 16 | `ServiceBay.125.v2`, `ServiceBay.250.v2`, `ServiceModule18`, `ServiceModule25`, `Size1to0ServiceModule`, `fairingSize1`, `fairingSize1p5`, `fairingSize2`, `fairingSize3`, `fairingSize4`, `mk2CargoBayL`, `mk2CargoBayS`, `mk3CargoBayL`, `mk3CargoBayM`, `mk3CargoBayS`, `mk3CargoRamp` |
| Pods | 6 | `MEMLander`, `Mk2Pod`, `kv1Pod`, `kv2Pod`, `kv3Pod`, `seatExternalCmd` |
| Propulsion | 5 | `mk2.1m.AdapterLong`, `mk2.1m.Bicoupler`, `mk2SpacePlaneAdapter`, `monopropMiniSphere`, `noseConeAdapter` |
| Robotics | 22 | `RotorEngine.02`, `RotorEngine.03`, `controller1000`, `hinge.01`, `hinge.01.s`, `hinge.03`, `hinge.03.s`, `hinge.04`, `piston.01`, `piston.02`, `piston.03`, `piston.04`, `rotoServo.00`, `rotoServo.02`, `rotoServo.03`, `rotoServo.04`, `rotor.01`, `rotor.01s`, `rotor.02`, `rotor.02s`, `rotor.03`, `rotor.03s` |
| Science | 15 | `InfraredTelescope`, `Large.Crewed.Lab`, `Magnetometer`, `OrbitalScanner`, `RobotArmScanner.S1`, `RobotArmScanner.S2`, `RobotArmScanner.S3`, `ScienceBox`, `SurfaceScanner`, `SurveyScanner`, `science.module`, `sensorAccelerometer`, `sensorAtmosphere`, `sensorBarometer`, `sensorGravimeter` |
| Structural | 51 | `EquiTriangle0`, `EquiTriangle1`, `EquiTriangle1p5`, `EquiTriangle2`, `Mk1FuselageStructural`, `Panel0`, `Panel1`, `Panel1p5`, `Panel2`, `Triangle0`, `Triangle1`, `Triangle1p5`, `Triangle2`, `Tube1`, `Tube1p5`, `Tube2`, `Tube3`, `Tube4`, `adapterEngines`, `adapterLargeSmallBi`, `adapterLargeSmallQuad`, `adapterLargeSmallTri`, `adapterSmallMiniShort`, `adapterSmallMiniTall`, `lGripPad`, `lGripStrip`, `largeAdapter`, `largeAdapter2`, `launchClamp1`, `mGripPad`, `sGripPad`, `sGripStrip`, `smallHardpoint`, `stackBiCoupler.v2`, `stackPoint1`, `stackQuadCoupler`, `stackTriCoupler.v2`, `stationHub`, `structuralIBeam1`, `structuralIBeam2`, `structuralIBeam3`, `structuralMiniNode`, `structuralPanel1`, `structuralPanel2`, `structuralPylon`, `strutConnector`, `strutCube`, `strutOcto`, `trussAdapter`, `trussPiece1x`, `trussPiece3x` |
| Thermal | 6 | `HeatShield0`, `HeatShield1`, `HeatShield1p5`, `HeatShield2`, `HeatShield3`, `InflatableHeatShield` |
| Utility | 31 | `ISRU`, `LaunchEscapeSystem`, `MK1CrewCabin`, `MiniDrill`, `MiniISRU`, `RadialDrill`, `crewCabin`, `domeLight1`, `fireworksLauncherBig`, `fireworksLauncherSmall`, `flagPartFlat`, `flagPartSize0`, `flagPartSize1`, `flagPartSize1p5`, `flagPartSize2`, `flagPartSize3`, `flagPartSize4`, `ladder1`, `mk2CrewCabin`, `mk3CrewCabin`, `navLight1`, `parachuteDrogue`, `parachuteLarge`, `parachuteRadial`, `parachuteSingle`, `radialDrogue`, `spotLight2.v2`, `spotLight3`, `stripLight1`, `telescopicLadder`, `telescopicLadderBay` |
<!-- /census:backlog -->

Two parts are in the backlog by decision, not by omission. The old design had a nuclear thermal engine for them; it is **not carried over** (§11, decision 10), and nothing in the format, the converter or `data/` models one:

<!-- census:dropped -->
| Part | Title | Old patch | Why it has no definition |
|---|---|---|---|
| `nuclearEngine` | LV-N "Nerv" Atomic Rocket Motor | `propulsion/liquidEngineLV-N.cfg` | Nova will design its own nuclear thruster, more immersive and technically founded than a reactor that throws hydrogen out of the back for high delta-v. Nothing models a nuclear thermal rocket until then (owner, 2026-12-10). |
| `restock-engine-cherenkov` | (ReStock Plus) | `propulsion/restock-engine-cherenkov.cfg` | As the LV-N: the old nuclear thermal engine is not carried over. |
<!-- /census:dropped -->

### 1.4 Parts the old design removed

The old design deleted these from the game (`!PART`): the jets and the RAPIER (no air-breathing model), the LiquidFuel-only fuselages (nothing burned LiquidFuel alone), and the stack separators (any decoupler could separate both sides). They have no definition. Whether they stay removed is the owner's; under D20 nothing of Nova's edits a `PART` config, so "removed" would have to become "hidden by the client".

<!-- census:removed -->
| Part | Title | Category | Patch |
|---|---|---|---|
| `JetEngine` | J-33 "Wheesley" Turbofan Engine | Engine | `propulsion/jetEngineBasic.cfg` |
| `RAPIER` | CR-7 R.A.P.I.E.R. Engine | Engine | `propulsion/rapierEngine.cfg` |
| `Separator.0` | TS-06 Stack Separator | Coupling | `structural/separators.cfg` |
| `Separator.1` | TS-12 Stack Separator | Coupling | `structural/separators.cfg` |
| `Separator.2` | TS-25 Stack Separator | Coupling | `structural/separators.cfg` |
| `Separator.3` | TS-37 Stack Separator | Coupling | `structural/separators.cfg` |
| `miniFuselage` | Mk0 Liquid Fuel Fuselage | Propulsion | `propulsion/miniFuselage.cfg` |
| `miniJetEngine` | J-20 "Juno" Basic Jet Engine | Engine | `propulsion/miniJet.cfg` |
| `mk2Fuselage` | Mk2 Liquid Fuel Fuselage | Propulsion | `propulsion/mk2Fuselage.cfg` |
| `mk2FuselageShortLiquid` | Mk2 Liquid Fuel Fuselage Short | Propulsion | `propulsion/mk2FuselageShortLiquid.cfg` |
| `mk3FuselageLF.100` | Mk3 Liquid Fuel Fuselage Long | FuelTank | `propulsion/mk3FuselageLF_100.cfg` |
| `mk3FuselageLF.25` | Mk3 Liquid Fuel Fuselage Short | FuelTank | `propulsion/mk3FuselageLF_25.cfg` |
| `mk3FuselageLF.50` | Mk3 Liquid Fuel Fuselage | FuelTank | `propulsion/mk3FuselageLF_50.cfg` |
| `turboFanEngine` | J-X4 "Whiplash" Turbo Ramjet Engine | Engine | `propulsion/jetEngineTurbo.cfg` |
| `turboFanSize2` | J-90 "Goliath" Turbofan Engine | Engine | `propulsion/jetEngineBig.cfg` |
| `turboJet` | J-404 "Panther" Afterburning Turbofan | Engine | `propulsion/jetEngineAfterburning.cfg` |
<!-- /census:removed -->

<!-- census:categories -->
| Category | Squad | Making History | Breaking Ground (`Serenity`) | Total |
|---|---:|---:|---:|---:|
| Aero | 53 | 2 | 14 | 69 |
| Cargo | 12 | 0 | 8 | 20 |
| Communication | 9 | 0 | 0 | 9 |
| Control | 9 | 0 | 0 | 9 |
| Coupling | 19 | 11 | 0 | 30 |
| Electrical | 19 | 0 | 0 | 19 |
| Engine | 34 | 8 | 0 | 42 |
| FuelTank | 39 | 16 | 0 | 55 |
| Ground | 13 | 1 | 0 | 14 |
| Payload | 11 | 5 | 0 | 16 |
| Pods | 23 | 5 | 0 | 28 |
| Propulsion | 15 | 1 | 0 | 16 |
| Robotics | 0 | 0 | 22 | 22 |
| Science | 14 | 0 | 3 | 17 |
| Structural | 29 | 17 | 5 | 51 |
| Thermal | 11 | 1 | 0 | 12 |
| Utility | 30 | 2 | 0 | 32 |
| **Player parts** | 340 | 69 | 52 | **461** |
| Not offered | 18 | 2 | 2 | 22 |

Not offered: `HighGainAntenna5`, `PotatoComet`, `PotatoRoid`, `Size2LFB`, `flag`, `kerbalEVA`, `kerbalEVAFuture`, `kerbalEVASlimSuit`, `kerbalEVASlimSuitFemale`, `kerbalEVAVintage`, `kerbalEVAfemale`, `kerbalEVAfemaleFuture`, `kerbalEVAfemaleVintage`, `liquidEngine`, `liquidEngine2`, `mk2LanderCabin`, `probeCoreHex`, `rocketNoseCone.v2`, `roverBody`, `smallRadialEngine`, `spotLight1`, `spotLight2`.

Names defined in more than one file (the first is kept): `kerbalEVA`, `kerbalEVASlimSuit`, `kerbalEVASlimSuitFemale`, `kerbalEVAVintage`, `kerbalEVAfemale`, `kerbalEVAfemaleVintage`.
<!-- /census:categories -->

## 2. How to read the matrix

**Classification.** Each stock module gets exactly one:

| | Meaning |
|---|---|
| **simulate** | The behaviour has resource, thermal, comms, science or crew consequences: it is the server's. Usually there is also a KSP-side presentation. |
| **KSP-side** | Physics or presentation the stateless Nova module performs in KSP from server state: forces, torques, joints, animations, meshes. |
| **keep stock** | The stock module stays on the prefab and runs untouched. Only for modules with no gameplay state, no resources and no player controls (§4.3 argues each). |
| **drop** | Gone, or replaced wholesale by a Nova system. |
| **undecided** | The owner's call (§11). |

**Work items.** Several modules usually lean on one piece of work (`ModuleGimbal`, `ModuleRCSFX` and `ModuleReactionWheel` all wait on attitude allocation). Each row names its work item; §5 lists the items with size and dependencies. Sizes: **S** a day or two, **M** about a week, **L** several weeks or a design of its own.

**Blocking.** A need is *blocking* for a part when the part cannot do its job without it; otherwise it is fidelity, looks or a secondary function. The same module can be both: `ModuleReactionWheel` is blocking on a reaction-wheel part and not on a probe core. The rules are per module and part category, in `matrix.rs`.

- A part **works** when every blocking need is built. This is the standard the slice craft's parts meet: the Swivel "works" with no gimbal, alternator, shroud or atmospheric Isp.
- A part is **complete** when every need is built.

`ModuleCargoPart` (on 359 parts: "can be stored in an inventory or placed on EVA") is counted as a need only on the Cargo-category items, where it is the whole point.

<!-- census:modules-classes -->
| Classification | Modules | Parts carrying at least one |
|---|---:|---:|
| simulate | 22 | 194 |
| KSP-side | 38 | 299 |
| keep stock | 16 | 170 |
| drop | 15 | 157 |
| undecided | 28 | 387 |

Modules in the configs with no row: none. Rows no config uses: none.
<!-- /census:modules-classes -->

## 3. Resources

<!-- census:resources -->
| Stock resource | Parts holding it | Capacity, all parts (units) | Parts where it does not start full | Parts burning it (engines, RCS) | t per unit | Stock `volume` (L per unit) | kg/L at stock's volume | kg/L if a unit is a litre | Flow mode | Transfer |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---|
| `LiquidFuel` | 63 | 110069.2 | 3 | 31 | 0.005 | 5 | 1 | 5 | STACK_PRIORITY_SEARCH | PUMP |
| `Oxidizer` | 49 | 109326.8 | 0 | 25 | 0.005 | 5 | 1 | 5 | STACK_PRIORITY_SEARCH | PUMP |
| `SolidFuel` | 12 | 34307 | 0 | 12 | 0.0075 | 5 | 1.5 | 7.5 | NO_FLOW | NONE |
| `MonoPropellant` | 21 | 4232.5 | 0 | 7 | 0.004 | 5 | 0.8 | 4 | STAGE_PRIORITY_FLOW | PUMP |
| `XenonGas` | 4 | 10625 | 0 | 1 | 0.0001 | 0.1 | 1 | 0.1 | STAGE_PRIORITY_FLOW | PUMP |
| `ElectricCharge` | 34 | 14455 | 0 | 1 | 0 | – | – | 0 | STAGE_PRIORITY_FLOW | PUMP |
| `IntakeAir` | 12 | 30.4 | 0 | 6 | 0.005 | – | – | 5 | ALL_VESSEL | PUMP |
| `EVA Propellant` | 2 | 8 | 0 | 0 | 0.005 | – | – | 5 | NO_FLOW | PUMP |
| `Ore` | 3 | 1875 | 3 | 0 | 0.01 | 5 | 2 | 10 | ALL_VESSEL | PUMP |
| `Ablator` | 8 | 3410 | 0 | 0 | 0.001 | 1 | 1 | 1 | NO_FLOW | NONE |

Player parts only; the kerbal parts hold `EVA Propellant`.
<!-- /census:resources -->

The table above is stock's data. Nova does not use stock's resources.

### 3.1 Nova's resources

Nova's resources are the old design's registry (`mod/Nova.Core/Resources/Resource.cs`), now `data/Resources/Nova.toml`. Fluids are litres and kg/L; electric charge and heat are joules, their rates watts. The densities are gameplay values, round and near the real ones; the tank volumes and mixture ratios below were balanced against them.

| Resource | | kg/L | Boil-off a day, uncooled | Boils at | Notes |
|---|---|---:|---:|---:|---|
| Electric Charge | EC | – | – | – | Joules. A part holds it in a `[battery]`. |
| Heat | Heat | – | – | – | Joules. Declared; the server has no thermal model yet. |
| RP-1 | RP-1 | 0.8 | – | – | Kerosene. |
| Liquid Oxygen | LOX | 1.2 | 1 % | 90.2 K | |
| Liquid Hydrogen | LH2 | 0.07 | 3 % | 20.3 K | |
| Methane | CH4 | 0.42 | 0.5 % | 111.7 K | |
| Hydrazine | N2H4 | 1.0 | – | – | Monopropellant, and the hypergolic fuel. |
| NTO | NTO | 1.45 | – | – | The hypergolic oxidiser. |
| Xenon | Xe | 2.0 | – | – | Supercritical, as Dawn carried it; stock's is about 1. |
| Solid Propellant | APCP | 1.8 | – | – | One pre-mixed grain. |

Boil-off is a fraction of the tank's *capacity* per Earth day under the plain insulation (MLI) every tank has by default; a tank can be given better (`heavy_mli`, `bac`, `zbo`), which takes 5–10 % of its volume. **Every stock LF/Ox tank holds oxygen by default, so every one of them now boils off 1 % of its oxygen capacity a day** unless its insulation is changed, which no editor can do yet. Over a launch that is grams; over a year in orbit it is the tank.

What stock's resources are to Nova:

| Stock resource | In Nova |
|---|---|
| LiquidFuel, Oxidizer | Gone. A tank is a volume holding real propellants (§3.2). |
| MonoPropellant | Hydrazine. |
| XenonGas | Xenon. |
| SolidFuel | Solid Propellant, in a tank volume that holds nothing else (`holds`, added in porting: the old editor would have let a booster be refilled with oxygen). It still joins its stage's propellant node like any tank; a tank *private to its part* does not exist yet (§7). |
| ElectricCharge | Electric Charge in a `[battery]`, in joules. There is no fixed rate of exchange: the old design re-specced each battery (§10 lists 9 to 60 kJ per stock unit). |
| IntakeAir | Nothing: the old design removed the jets. |
| Ore, Ablator, EVA Propellant | No design. ISRU and EVA are deferred (§11); the heat shields are in the backlog. |

Life support (D10: O₂, CO₂, water, food, waste, cabin atmospheres) has no part and no design; a crewed pod is supported without it (§11).

### 3.2 How a stock tank became a Nova tank

A tank is a **volume in litres** (`[tank_volume]`: `volume_l`, and `max_rate_l_per_s`, the pipe capacity in or out) divided into slices (`[[tank]]`: a resource, a capacity, an insulation tier). The definition's slices are the *default loadout*; a craft may divide the volume differently, within Σ capacity × (1 + insulation penalty) ≤ volume. The old editor let the player do that for any tank and any resources (its op was `setTankCustom`; its presets lived in the UI and were never finished, and its insulation ops had the atomicity bugs of issue #20). The server carries the volume and checks the default loadout against it; reconfiguring is not built, except that a craft fixture can state a loadout (`CraftPart::tanks`), which the slice craft needs.

<!-- census:tanks -->
| Stock contents → Nova default contents | Parts | Litres per stock unit | Nova mass / stock mass | More than 10 % from stock's mass |
|---|---:|---:|---:|---|
| LiquidFuel + Oxidizer → RP-1 + Liquid Oxygen | 29 | 5.000 | 1.04 |  |
| MonoPropellant → Hydrazine | 9 | 4.000 | 1.00 |  |
| SolidFuel → Solid Propellant | 9 | 4.167 – 4.375 | 1.00 – 1.05 |  |
| XenonGas → Xenon | 3 | 0.050 | 1.00 |  |
<!-- /census:tanks -->

- **LF/Ox tanks: 5 litres per stock unit**, which is stock's own `volume` for both resources, filled 40 % RP-1 and 60 % oxygen by volume: the kerolox mixture exactly, so a kerolox engine empties both together. An FL-T400 (180 + 220 units, 2000 kg) is 2000 L: 800 L of RP-1 and 1200 L of oxygen, 2080 kg. Dry masses are stock's.
- **Monopropellant: 4 litres per unit**, which is stock's mass exactly at hydrazine's 1 kg/L.
- **Solids: stock's mass at 1.8 kg/L**, rounded up to the next 5 L.
- **Xenon: stock's mass at 2 kg/L**, so 0.05 L per unit.

Every tank follows its rule. Eight did not in the old data (the Twin-Boar's at 1 L per unit, five monopropellant tanks at 5, one at 1) and were corrected in porting (§10.1).

### 3.3 Mixtures

An engine's propellants come from its `chemistry`: in the old design a `novaChemistry` tag on the part, expanded at load by `_finalize/chemistry.cfg`. The ported definitions have the propellants written out and keep the tag.

<!-- census:chemistry -->
| Chemistry | Propellants, by volume | Mixture kg/L | By mass | Stock engines | ReStock Plus engines |
|---|---|---:|---|---|---:|
| `hydrolox` | Liquid Hydrogen 3 : Liquid Oxygen 1 | 0.3525 | Liquid Hydrogen 15 %, Liquid Oxygen 85 % | `SSME`, `Size3AdvancedEngine`, `Size3EngineCluster`, `liquidEngine2-2.v2`, `toroidalAerospike` | 2 |
| `hypergolic` | Hydrazine 1 : NTO 1 | 1.225 | Hydrazine 41 %, NTO 59 % | `microEngine.v2`, `radialEngineMini.v2`, `radialLiquidEngine1-2`, `smallRadialEngine.v2` | 0 |
| `ion` | Xenon 1 | 2 | Xenon 100 % | `ionEngine` | 0 |
| `kerolox` | RP-1 2 : Liquid Oxygen 3 | 1.04 | RP-1 31 %, Liquid Oxygen 69 % | `Size2LFB`, `Size2LFB.v2`, `engineLargeSkipper.v2`, `liquidEngine.v2`, `liquidEngine2.v2`, `liquidEngineMainsail.v2` | 8 |
| `methalox` | Methane 4 : Liquid Oxygen 5 | 0.8533 | Methane 22 %, Liquid Oxygen 78 % | `liquidEngine3.v2`, `liquidEngineMini.v2` | 0 |
| `monoprop` | Hydrazine 1 | 1 | Hydrazine 100 % | `omsEngine` | 0 |
| `srb` | Solid Propellant 1 | 1.8 | Solid Propellant 100 % | `Clydesdale`, `MassiveBooster`, `Mite`, `Shrimp`, `Thoroughbred`, `sepMotor1`, `solidBooster.sm.v2`, `solidBooster.v2`, `solidBooster1-1` | 5 |
<!-- /census:chemistry -->

The ratios are gameplay values, by volume. The old design's own note: do not replace them with real volumetric mixture ratios without rebalancing every tank against them.

**The default loadout feeds kerolox engines only.** A methane, hydrogen or hypergolic engine under a stock tank burns nothing until the tank is filled for it. That is by design (the player configures tanks) and it is the reason the slice craft states its upper tank's contents.

### 3.4 Delta-v against stock

The design goal: a stock tank and engine are worth roughly the delta-v in Nova that they are in stock. Measured, not tuned (`crates/stock-census/src/dv.rs`): full tanks, vacuum Isp, the same dry masses and payload on both sides.

<!-- census:deltav -->
| Stack | Payload t | Dry t | Stock: propellant t | Isp s | Δv m/s | Nova as shipped: propellant t | Isp s | Δv m/s | vs stock | Nova, tank filled for the engine: propellant t | Δv m/s | vs stock |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| FL-T400 + LV-909 "Terrier" | 1 | 1.75 | 2 | 345 | 2579 | cannot burn it (methalox) | 360 | – | – | 1.71 | 2403 | -7 % |
| FL-T800 + LV-T45 "Swivel" | 2 | 4 | 4 | 320 | 2175 | 4.16 | 315 | 2202 | +1 % | 4.16 | 2202 | +1 % |
| FL-T800 + LV-T30 "Reliant" | 2 | 3.75 | 4 | 310 | 2207 | 4.16 | 304 | 2225 | +1 % | 4.16 | 2225 | +1 % |
| Oscar-B + 48-7S "Spark" | 0.2 | 0.36 | 0.2 | 320 | 1402 | cannot burn it (methalox) | 350 | – | – | 0.17 | 1347 | -4 % |
| Oscar-B + LV-1 "Ant" | 0.1 | 0.15 | 0.2 | 315 | 2678 | cannot burn it (hypergolic) | 309 | – | – | 0.25 | 2998 | +12 % |
| X200-16 + RE-L10 "Poodle" | 5 | 7.75 | 8 | 350 | 2434 | cannot burn it (hydrolox) | 462 | – | – | 2.82 | 1406 | -42 % |
| X200-32 + RE-I5 "Skipper" | 10 | 15 | 16 | 320 | 2278 | 16.64 | 338 | 2474 | +9 % | 16.64 | 2474 | +9 % |
| Jumbo-64 + RE-M3 "Mainsail" | 20 | 30 | 32 | 310 | 2207 | 33.28 | 304 | 2225 | +1 % | 33.28 | 2225 | +1 % |
| S3-14400 + KR-2L+ "Rhino" | 50 | 68 | 72 | 340 | 2408 | cannot burn it (hydrolox) | 448 | – | – | 25.38 | 1393 | -42 % |
| S3-14400 + KS-25x4 "Mammoth" | 50 | 74 | 72 | 315 | 2099 | cannot burn it (hydrolox) | 452 | – | – | 25.38 | 1307 | -38 % |
| LFB KR-1x2 "Twin-Boar" (its own tank) | 20 | 30.5 | 32 | 300 | 2111 | 33.28 | 304 | 2199 | +4 % | 33.28 | 2199 | +4 % |
| FL-T800 + T-1 "Dart" | 2 | 3.5 | 4 | 340 | 2541 | cannot burn it (hydrolox) | 436 | – | – | 1.41 | 1447 | -43 % |
| RT-5 "Flea" | 1 | 1.45 | 1.05 | 165 | 881 | 1.05 | 225 | 1205 | +37 % | 1.05 | 1205 | +37 % |
| RT-10 "Hammer" | 2 | 2.75 | 2.81 | 195 | 1347 | 2.82 | 235 | 1625 | +21 % | 2.82 | 1625 | +21 % |
| BACC "Thumper" | 5 | 6.5 | 6.15 | 210 | 1371 | 6.16 | 250 | 1634 | +19 % | 6.16 | 1634 | +19 % |
| S1 SRB-KD25k "Kickback" | 10 | 14.5 | 19.5 | 220 | 1839 | 19.5 | 268 | 2240 | +22 % | 19.5 | 2240 | +22 % |
| FL-R25 + O-10 "Puff" | 0.5 | 0.67 | 0.48 | 250 | 1324 | 0.48 | 240 | 1272 | -4 % | 0.48 | 1272 | -4 % |
| PB-X150 + IX-6315 "Dawn" | 0.3 | 0.57 | 0.07 | 4200 | 4867 | 0.07 | 3100 | 3592 | -26 % | 0.07 | 3592 | -26 % |

Dry mass is the engine, the tank and the payload; it is the same on both sides. Wet mass is dry plus propellant. "As shipped" is the tank's default loadout (kerosene and oxygen for every stock LF/Ox tank); "filled for the engine" is the tank's whole volume at the engine's mixture ratio.
<!-- /census:deltav -->

<!-- census:deltav-chemistry -->
| Nova chemistry | Engines | Stacks | Stacks that burn the default loadout | … Δv vs stock: least | median | most | Tank filled for the engine, Δv vs stock: least | median | most |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| hydrolox | 5 | 64 | 0 | – | – | – | -46 % | -41 % | -35 % |
| hypergolic | 4 | 46 | 0 | – | – | – | +12 % | +21 % | +23 % |
| ion | 1 | 1 | 1 | -26 % | -26 % | -26 % | -26 % | -26 % | -26 % |
| kerolox | 5 | 63 | 63 | +1 % | +1 % | +9 % | +1 % | +1 % | +9 % |
| methalox | 2 | 34 | 0 | – | – | – | -8 % | -6 % | -2 % |
| monoprop | 1 | 4 | 4 | -4 % | -4 % | -4 % | -4 % | -4 % | -4 % |
| srb | 9 | 9 | 9 | -3 % | +19 % | +37 % | -3 % | +19 % | +37 % |
| **All** | 27 | 221 | 77 | -26 % | +1 % | +37 % | -46 % | +1 % | +37 % |

A stack is one engine under one tank, for every engine and tank with a design where the engine weighs between 1 % and 50 % of the full stock tank, with a payload of half the full stock tank; an engine with its own tank is a stack by itself. Tank filled for the engine: 103 of 221 stacks are within 10 % of stock's Δv, 126 within 20 %. Default loadout: 69 of the 77 that can burn it are within 10 %.
<!-- /census:deltav-chemistry -->

<!-- census:deltav-engines -->
| Engine | Nova chemistry | Isp s, stock | Isp s, Nova | Stacks | Default loadout, Δv vs stock | Tank filled for the engine, Δv vs stock: least | median | most | |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| `Clydesdale` S2-33 "Clydesdale" Solid Fuel Booster | srb | 235 | 272 | 1 | +16 % | +16 % | +16 % | +16 % | **outlier** |
| `MassiveBooster` S1 SRB-KD25k "Kickback" Solid Fuel Booster | srb | 220 | 268 | 1 | +22 % | +22 % | +22 % | +22 % | **outlier** |
| `Mite` FM1 "Mite" Solid Fuel Booster | srb | 210 | 200 | 1 | -3 % | -3 % | -3 % | -3 % |  |
| `SSME` S3 KS-25 "Vector" Liquid Fuel Engine | hydrolox | 315 | 452 | 13 | cannot burn it | -39 % | -37 % | -35 % | **outlier** |
| `Shrimp` F3S0 "Shrimp" Solid Fuel Booster | srb | 215 | 220 | 1 | +2 % | +2 % | +2 % | +2 % |  |
| `Size2LFB.v2` LFB KR-1x2 "Twin-Boar" Liquid Fuel Engine | kerolox | 300 | 304 | 1 | +4 % | +4 % | +4 % | +4 % |  |
| `Size3AdvancedEngine` Kerbodyne KR-2L+ "Rhino" Liquid Fuel Engine | hydrolox | 340 | 448 | 7 | cannot burn it | -44 % | -42 % | -41 % | **outlier** |
| `Size3EngineCluster` S3 KS-25x4 "Mammoth" Liquid Fuel Engine | hydrolox | 315 | 452 | 4 | cannot burn it | -39 % | -38 % | -36 % | **outlier** |
| `Thoroughbred` S2-17 "Thoroughbred" Solid Fuel Booster | srb | 230 | 270 | 1 | +17 % | +17 % | +17 % | +17 % | **outlier** |
| `engineLargeSkipper.v2` RE-I5 "Skipper" Liquid Fuel Engine | kerolox | 320 | 338 | 13 | +9 % | +8 % | +9 % | +9 % |  |
| `ionEngine` IX-6315 "Dawn" Electric Propulsion System | ion | 4200 | 3100 | 1 | -26 % | -26 % | -26 % | -26 % | **outlier** |
| `liquidEngine.v2` LV-T30 "Reliant" Liquid Fuel Engine | kerolox | 310 | 304 | 19 | +1 % | +1 % | +1 % | +1 % |  |
| `liquidEngine2-2.v2` RE-L10 "Poodle" Liquid Fuel Engine | hydrolox | 350 | 462 | 19 | cannot burn it | -44 % | -41 % | -39 % | **outlier** |
| `liquidEngine2.v2` LV-T45 "Swivel" Liquid Fuel Engine | kerolox | 320 | 315 | 19 | +1 % | +1 % | +1 % | +1 % |  |
| `liquidEngine3.v2` LV-909 "Terrier" Liquid Fuel Engine | methalox | 345 | 360 | 20 | cannot burn it | -8 % | -6 % | -6 % |  |
| `liquidEngineMainsail.v2` RE-M3 "Mainsail" Liquid Fuel Engine | kerolox | 310 | 304 | 11 | +1 % | +1 % | +1 % | +1 % |  |
| `liquidEngineMini.v2` 48-7S "Spark" Liquid Fuel Engine | methalox | 320 | 350 | 14 | cannot burn it | -3 % | -2 % | -2 % |  |
| `microEngine.v2` LV-1 "Ant" Liquid Fuel Engine | hypergolic | 315 | 309 | 6 | cannot burn it | +12 % | +12 % | +13 % | **outlier** |
| `omsEngine` O-10 "Puff" MonoPropellant Fuel Engine | monoprop | 250 | 240 | 4 | -4 % | -4 % | -4 % | -4 % |  |
| `radialEngineMini.v2` LV-1R "Spider" Liquid Fuel Engine | hypergolic | 290 | 304 | 6 | cannot burn it | +20 % | +20 % | +20 % | **outlier** |
| `radialLiquidEngine1-2` Mk-55 "Thud" Liquid Fuel Engine | hypergolic | 305 | 324 | 21 | cannot burn it | +21 % | +22 % | +23 % | **outlier** |
| `sepMotor1` Sepratron I | srb | 154 | 180 | 1 | +21 % | +21 % | +21 % | +21 % | **outlier** |
| `smallRadialEngine.v2` 24-77 "Twitch" Liquid Fuel Engine | hypergolic | 290 | 304 | 13 | cannot burn it | +20 % | +20 % | +21 % | **outlier** |
| `solidBooster.sm.v2` RT-5 "Flea" Solid Fuel Booster | srb | 165 | 225 | 1 | +37 % | +37 % | +37 % | +37 % | **outlier** |
| `solidBooster.v2` RT-10 "Hammer" Solid Fuel Booster | srb | 195 | 235 | 1 | +21 % | +21 % | +21 % | +21 % | **outlier** |
| `solidBooster1-1` BACC "Thumper" Solid Fuel Booster | srb | 210 | 250 | 1 | +19 % | +19 % | +19 % | +19 % | **outlier** |
| `toroidalAerospike` T-1 Toroidal Aerospike "Dart" Liquid Fuel Engine | hydrolox | 340 | 436 | 21 | cannot burn it | -46 % | -42 % | -41 % | **outlier** |

An outlier is an engine whose median stack, with its tank filled for it, is more than 10 % from stock's Δv.
<!-- /census:deltav-engines -->

What the numbers say:

- **Kerolox is on target**: the Reliant, Swivel and Mainsail are within 1 % of stock, the Skipper 9 % up (its Isp was raised from 320 to 338 s).
- **Methalox is close**: 2–8 % down, once the tank is filled for it.
- **The Twin-Boar is on target too**, now that its tank is 5 L per unit like the rest (§10.1); as the old data had it, it was 72 % down.
- **Hydrolox is about 40 % down**, all five engines, **and that is the design** (§11, decision 9): hydrogen stages need bigger tanks. Hydrogen at 0.07 kg/L and a 3:1 volume mixture put 0.35 kg in a litre where kerolox puts 1.04; Isp 436–462 s against stock's 315–350 does not make that up, and is not meant to. Nothing is resized for it.
- **Hypergolics are 12–23 % up**: the mixture is denser than stock's (1.225 kg/L).
- **Solids are 16–37 % up** (two small ones within 3 %): the propellant mass was matched to stock's and the vacuum Isp raised (the Hammer 195 → 235 s, the Flea 165 → 225 s).
- **The Dawn is 26 % down**: the same xenon mass at 3100 s against stock's 4200 s.

### 3.5 Resources stock lacks

- **Heat** is declared as a resource and in the RTG, radiator and ion-engine definitions; nothing simulates it. Stock's own part-temperature model stays in KSP (§4.5).
- **Life support** (D10): see above.

## 4. The coverage matrix

Columns: *Parts* is how many of the 483 parts name the module; *Uses* counts repeats within a part.

### 4.1 Simulate on the server

<!-- census:modules-sim -->
| Stock module | Parts | Uses | Work item | Size | Representative parts | What it is, and what happens to it |
|---|---:|---:|---|:-:|---|---|
| `ModuleCommand` | 30 | 30 | `command` | - | `HECS2.ProbeCore`, `MEMLander`, `Mark1Cockpit`, … | uncrewed exists; crewed needs crew; hibernation and control loss are command-full |
| `ModuleEngines` | 27 | 27 | `engine` | - | `Clydesdale`, `LiquidEngineKE-1`, `LiquidEngineLV-T91`, … | thrust and propellant on the server; by fields also srb, ion, jet, engine-atm |
| `ModuleDecouple` | 26 | 26 | `decoupler` | - | `Decoupler.0`, `Decoupler.1`, `Decoupler.1p5`, … | stack decouplers exist; separators and engine plates do not |
| `ModuleAlternator` | 25 | 26 | `alternator` | S | `JetEngine`, `LiquidEngineKE-1`, `LiquidEngineLV-T91`, … | EC from engine activity |
| `ModuleReactionWheel` | 24 | 24 | `reaction-wheel` | M | `HECS2.ProbeCore`, `Mark1Cockpit`, `Mark2Cockpit`, … | torque applied by the client, EC on the server |
| `ModuleEnginesFX` | 21 | 23 | `engine` | - | `JetEngine`, `LaunchEscapeSystem`, `LiquidEngineRV-1`, … | the same module with named effects |
| `ModuleResourceAutoShiftState` | 19 | 19 | `robotics` | L | `hinge.01`, `hinge.01.s`, `hinge.03`, … | cuts a servo's draw when the resource runs out |
| `ModuleLight` | 14 | 14 | `light` | S | `GearLarge`, `GearMedium`, `GearSmall`, … | an EC load with a switch; the lamp is drawn from state |
| `ModuleResourceIntake` | 12 | 12 | `jet` | L | `CircularIntake`, `IntakeRadialLong`, `MK1IntakeFuselage`, … | produces IntakeAir from airspeed and density |
| `ModuleDeployableSolarPanel` | 11 | 11 | `solar-deploy` | M | `LgRadialSolarPanel`, `largeSolarPanel`, `solarPanelOX10C`, … | fixed panels are covered today; deployable/tracking ones need deploy state and sun exposure |
| `ModuleRCSFX` | 7 | 7 | `rcs` | M | `MEMLander`, `RCSBlock.v2`, `RCSLinearSmall`, … | per-nozzle thrust and propellant |
| `ModuleActiveRadiator` | 6 | 6 | `thermal` | L | `foldingRadLarge`, `foldingRadMed`, `foldingRadSmall`, … | moves heat from other parts for EC |
| `ModuleAnchoredDecoupler` | 6 | 6 | `decoupler-radial` | S | `kv1Pod`, `kv2Pod`, `kv3Pod`, … | radial decouplers |
| `ModuleCoreHeat` | 5 | 5 | `thermal` | L | `ISRU`, `MiniDrill`, `MiniISRU`, … | the core-temperature model of drills, converters and the RTG |
| `ModuleResourceConverter` | 4 | 10 | `fuel-cell` | - | `FuelCell`, `FuelCellArray`, `ISRU`, … | fuel cells exist; ISRU converters are isru |
| `ModuleWheelMotor` | 4 | 4 | `wheels` | L | `roverWheel1`, `roverWheel2`, `roverWheelM1-F`, … | drive torque for EC |
| `ModuleFuelJettison` | 3 | 3 | `resource-ops` | S | `LargeTank`, `RadialOreTank`, `SmallTank` | an EVA 'dump the tank' button |
| `MultiModeEngine` | 2 | 2 | `multimode` | M | `RAPIER`, `turboJet` | switches between two ModuleEnginesFX |
| `ModuleGenerator` | 2 | 2 | `generator` | - | `launchClamp1`, `rtg` | RTG, launch-clamp ground power |
| `ModuleWheelMotorSteering` | 1 | 1 | `wheels` | L | `roverWheel3` | differential steering by motor |
| `ModuleResourceDrain` | 1 | 1 | `resource-ops` | S | `ReleaseValve` | the release valve: vents chosen resources, with thrust |
| `ModuleRoboticController` | 1 | 1 | `robotics` | L | `controller1000` | the KAL-1000 sequencer |
<!-- /census:modules-sim -->

What each needs from the schema and the solver:

| Work item | Existing component, or what is new | Solver and simulation features it leans on |
|---|---|---|
| `engine` (exists) | `[engine]` | Process with propellant input ports; reach by stage. |
| `engine-atm` | `[engine]` gains an Isp curve | Static pressure is already in `FrameInput`. Thrust at fixed throttle now varies during ascent: mass flow is constant, thrust is `Isp(p) × g₀ × ṁ`, so the *solver* is unaffected and only the thrust reported to the client changes per frame. (Stock holds fuel flow constant and scales thrust; follow that.) |
| `alternator` | New output port on the engine process | A producer tied to a load's activity: electrical output proportional to the engine's activity, not separately curtailable. Needs the "must be absorbed or discarded" answer for a by-product (spec §3.4: make it discardable). |
| `srb` | `[engine]` flags: throttle locked, no shutdown; a private tank | Demand is 1 from ignition to burnout. Private propellant: the tank sits on a node of its own, not the stage's. |
| `ion` | `[engine]` with an electrical input in watts | A process mixing resources (already allowed). The old design added heat and trip thresholds; not required for stock parity. |
| `multimode` | `[[engine]]` (a list) with one active | Mode is discrete state changed by an operation; a re-solve at the switch. Also covers a part with two independent engines. |
| `jet` | `[engine]` with velocity and density curves; `[intake]` | A resource with no store. Intake supply and jet thrust depend on airspeed and air density every frame, so both are player-driven-rate quantities (arch §4 "the exception"): the client supplies air state per frame, the server holds a tolerance before re-solving (spec §6.3). Spool-up is a ramp trajectory. |
| `rcs` | New `[rcs]`: thrust per nozzle, Isp, propellants, transform name | Needs `attitude`. A process per thruster block whose demand comes from allocation each frame. |
| `reaction-wheel` | New `[reaction_wheel]`: torque per axis, watts at full torque | Needs `attitude`. A load whose demand follows torque used. The old design buffered 10 s of charge to keep the solver out of the frame loop; with player-driven rates capped (arch §4) that should not be needed. |
| `command` (exists) / `command-full` | `command`, `[load]`; gains crew requirement, hibernation factor, control points | Control level is derived state: powered, crewed, linked. A threshold on the battery (already used for the low-battery alarm) and, later, comms. |
| `solar-deploy` | `[solar]` gains tracking and deploy; uses `deploy` | Sunlight schedule exists. Exposure against sun angle is a held trajectory value for fixed panels on a rotating vessel; part-on-part shadowing is only knowable in KSP (§12). |
| `generator` (exists) | `[generator]` | The old RTG decayed (exponential-decay primitive, spec §6.3). Stock's does not. |
| `fuel-cell` (exists) | `[fuel_cell]` | Stock's runs whenever switched on; Nova's hysteresis thresholds are its own. |
| `light` | New `[light]`: watts | An on/off load. |
| `thermal` | New `[radiator]`, core-heat parameters on converters and drills | Heat as a resource with no store or with a thermal-mass store; first-order approach (spec §6.3). The first user of trajectories in a shipped component. |
| `resource-ops` | No part data beyond `[drain]` on the valve | A drain is a process into a vent (spec §3.4). |
| `isru`, `robotics` controller, wheel motors | See §4.5 | |

### 4.2 KSP-side behaviour driven by server state

<!-- census:modules-ksp -->
| Stock module | Parts | Uses | Work item | Size | Representative parts | What it is, and what happens to it |
|---|---:|---:|---|:-:|---|---|
| `ModulePartVariants` | 161 | 161 | `variants` | M | `Decoupler.0`, `Decoupler.1`, `Decoupler.1p5`, … | the default variant works; choosing one is craft data |
| `ModuleJettison` | 37 | 43 | `jettison` | S | `EnginePlate1p5`, `EnginePlate2`, `EnginePlate3`, … | engine shroud / heat-shield cover; today hidden for good |
| `ModuleSurfaceFX` | 36 | 39 | `engine-fx` | M | `Clydesdale`, `JetEngine`, `LiquidEngineKE-1`, … | ground dust under the exhaust; asks the stock engine module for thrust |
| `FXModuleAnimateThrottle` | 33 | 38 | `engine-fx` | M | `Clydesdale`, `MassiveBooster`, `Mite`, … | samples an animation by throttle or heat; asks the stock engine module, which is gone |
| `ModuleGimbal` | 28 | 29 | `gimbal` | M | `Clydesdale`, `LiquidEngineKE-1`, `LiquidEngineLV-T91`, … | client rotates gimbal transforms to the server's deflection |
| `ModuleControlSurface` | 24 | 24 | `control-surface` | M | `AdvancedCanard`, `CanardController`, `R8winglet`, … | a lifting surface that deflects on input and can be deployed |
| `ModuleAnimateGeneric` | 20 | 20 | `deploy` | M | `GooExperiment`, `GrapplingDevice`, `InflatableAirlock`, … | a toggled animation: bay doors, inflatable shield, cabin lights, nozzles |
| `ModuleSAS` | 14 | 14 | `sas` | S | `HECS2.ProbeCore`, `MpoProbe`, `MtmStage`, … | supplies the SAS level stock's autopilot checks |
| `ModuleAnimationGroup` | 14 | 14 | `deploy` | M | `DeployedCentralStation`, `DeployedGoExOb`, `DeployedIONExp`, … | deploy/retract that gates another module (drills, scanners, ISRU) |
| `ModuleWheelDamage` | 14 | 14 | `wheels` | L | `GearFixed`, `GearFree`, `GearLarge`, … | breaks under load; broken is state the server must hold |
| `ModuleDynamicNodes` | 13 | 13 | `engine-plate` | M | `EnginePlate1p5`, `EnginePlate2`, `EnginePlate3`, … | attach-node sets chosen in the editor |
| `ModuleWheelBrakes` | 10 | 10 | `wheels` | L | `GearFixed`, `GearLarge`, `GearMedium`, … | brake torque on the brakes group |
| `ModuleWheelDeployment` | 8 | 8 | `wheels` | L | `GearLarge`, `GearMedium`, `GearSmall`, … | extend/retract |
| `KerbalEVA` | 8 | 8 | `eva` | L | `kerbalEVA`, `kerbalEVAFuture`, `kerbalEVASlimSuit`, … | the kerbal on EVA: a part with a state machine, jetpack and inventory |
| `ModuleEvaChute` | 8 | 8 | `eva` | L | `kerbalEVA`, `kerbalEVAFuture`, `kerbalEVASlimSuit`, … | the kerbal's personal parachute |
| `ModuleRoboticServoRotor` | 8 | 8 | `robotics` | L | `RotorEngine.02`, `RotorEngine.03`, `rotor.01`, … | also the turboshaft and electric rotors |
| `ModuleWheelSteering` | 7 | 7 | `wheels` | L | `GearFree`, `GearSmall`, `SmallGearBay`, … | steers on input |
| `ModuleDockingNode` | 7 | 7 | `docking` | L | `InflatableAirlock`, `dockingPort1`, `dockingPort2`, … | acquire, latch, undock, crossfeed, target |
| `ModuleStructuralNode` | 6 | 61 | `fairing` | L | `MEMLander`, `fairingSize1`, `fairingSize1p5`, … | shows a truss when a node is in use (fairing interstage, engine plates) |
| `ModuleDeployableAntenna` | 6 | 6 | `deploy` | M | `HighGainAntenna`, `HighGainAntenna5`, `HighGainAntenna5.v2`, … | an antenna that unfolds; gates the transmitter |
| `FXModuleAnimateRCS` | 5 | 5 | `rcs` | M | `RCSBlock.v2`, `RCSLinearSmall`, `RCSblock.01.small`, … | nozzle glow from RCS thrust |
| `ModuleStructuralNodeToggle` | 5 | 5 | `fairing` | L | `fairingSize1`, `fairingSize1p5`, `fairingSize2`, … | the editor switch for those nodes |
| `ModuleProceduralFairing` | 5 | 5 | `fairing` | L | `fairingSize1`, `fairingSize1p5`, `fairingSize2`, … | player-drawn shell: mesh, mass, shielding, ejection |
| `ModuleParachute` | 5 | 5 | `parachute` | M | `parachuteDrogue`, `parachuteLarge`, `parachuteRadial`, … | staged; opens on pressure and altitude; drag and animation |
| `ModuleRoboticServoHinge` | 5 | 5 | `robotics` | L | `hinge.01`, `hinge.01.s`, `hinge.03`, … |  |
| `ModuleStatusLight` | 4 | 4 | `wheels` | L | `GearLarge`, `GearMedium`, `GearSmall`, … | gear-down lamp |
| `ModuleRoboticServoPiston` | 4 | 4 | `robotics` | L | `piston.01`, `piston.02`, `piston.03`, … |  |
| `ModuleRoboticRotationServo` | 4 | 4 | `robotics` | L | `rotoServo.00`, `rotoServo.02`, `rotoServo.03`, … |  |
| `ModuleDeployableRadiator` | 3 | 3 | `thermal` | L | `foldingRadLarge`, `foldingRadMed`, `foldingRadSmall` | the deploy half of a folding radiator |
| `ModuleServiceModule` | 3 | 3 | `jettison` | S | `ServiceModule18`, `ServiceModule25`, `Size1to0ServiceModule` | Making History service-module shell that is thrown off |
| `CModuleLinkedMesh` | 2 | 2 | `strut` | M | `fuelLine`, `strutConnector` | the stretched mesh of a strut or fuel line |
| `RetractableLadder` | 2 | 2 | `deploy` | M | `telescopicLadder`, `telescopicLadderBay` | ladder extend/retract |
| `ModuleGrappleNode` | 2 | 2 | `grapple` | L | `GrapplingDevice`, `smallClaw` | the claw |
| `CModuleStrut` | 1 | 1 | `strut` | M | `strutConnector` | a joint to a second part |
| `LaunchClamp` | 1 | 1 | `launch-clamp` | M | `launchClamp1` | anchors the vessel to the ground until staged |
| `ModuleAeroSurface` | 1 | 1 | `control-surface` | M | `airbrake1` | the airbrake: a control surface on the brakes group |
| `ModuleDeployablePart` | 1 | 1 | `deploy` | M | `Magnetometer` | base deployable (the magnetometer boom) |
| `KerbalSeat` | 1 | 1 | `eva` | L | `seatExternalCmd` | external command seat: a kerbal boards a part |
<!-- /census:modules-ksp -->

What the Nova module must do in KSP, and what crosses the protocol. "Out" is `FrameOutput.PartOutput` (per part, on change); "In" is `FrameInput` or an event.

| Work item | The Nova module does | Server → client | Client → server |
|---|---|---|---|
| `gimbal` | Rotates the gimbal transforms (names from the part's definition) before applying thrust | `PartOutput.gimbal` (exists, always zero) | Controls (exist) |
| `engine-fx` | Drives the part's `EFFECTS` (`running`, `engage`, `flameout`, …) from thrust fraction and transitions *of state it is shown*, never of events; implements `IEngineStatus` and `IThrustProvider` so that kept `FXModuleAnimateThrottle` and `ModuleSurfaceFX` work unchanged (§4.3) | thrust fraction (exists); ignited/flamed-out flags | – |
| `rcs` | Applies force at each thruster transform; per-nozzle effect power | `PartOutput.rcs_throttles` (exists, empty) | `Controls.rcs_translation` (exists); RCS on/off |
| `reaction-wheel` | `part.AddTorque` | `PartOutput.wheel_torque` (exists, zero) | Controls (exist) |
| `sas` | Reports the SAS level stock's autopilot asks the vessel for (stock sums `ModuleSAS.SASServiceLevel` through `PartValues`); stock's autopilot keeps computing the demand | SAS level per command part (static: `SimulatedPart`) | SAS mode, for saves (arch §8) |
| `jettison` | Shows the shroud while the server says the node below is occupied and the shroud not yet shed; on shedding, spawns the mesh as a physics object (cosmetic debris, never a vessel) | shroud state per part | – |
| `decoupler-radial`, `decoupler-omni` | As `Separate` today, with a direction and one or two joints | `Separate` (exists); the impulse direction | – |
| `engine-plate` | Applies the node set the craft chose; scales the shroud | variant / node set in the vessel definition | attach nodes per set in `ReportInstall` |
| `variants` | Calls stock's `ModulePartVariants.SetVariant` (kept, with its editor UI off) from the vessel definition | variant name per part in the structure | which variants exist, with nodes (reported today for node-moving ones only) |
| `parachute` | Runs deployment, drag cubes and animation; decides *when* (pressure, altitude, speed: KSP physics) | armed / cut, min pressure and deploy altitude settings | events: semi-deployed, deployed, cut, destroyed |
| `deploy` | Samples the animation at the server's fraction | a `Ramp` per deployable (position, rate, bounds) | breakage (`PartDestroyed` or a "deployable broken" event) |
| `solar-deploy` | As `deploy`, plus aims the pivot at the sun (pure rendering) | deploy ramp | sun exposure fraction where part shadowing matters (§12) |
| `control-surface` | Leaves lift to the kept stock module; writes its deflection and deploy inputs | deflection per surface (or: leave stock reading `ctrlState`, §11); deploy state, authority | – |
| `legs`, `wheels` | Leaves the wheel collider and suspension to kept stock modules; sets deployed state, brake, steer, motor torque limit | deploy ramp; motor enable and power limit; brake | broken/repaired; motor power actually used, each frame while driving |
| `docking` | Acquire forces, latch joint; undock impulse | `Separate` for undock; port state (ready, disabled, acquiring) | `VesselsDocked` (exists) |
| `grapple` | Creates the attach node at the contact point | as docking, plus pivot lock | `VesselsDocked` with a surface point instead of a port |
| `strut` | Creates the joint and the stretched mesh between the two parts named | strut pairs in the vessel definition | strut pairs in `StructureChanged` (editor); a broken strut |
| `fairing` | Builds the mesh and colliders from the cross-sections; ejects panels | cross-sections in the vessel definition; jettison | cross-sections from the editor; resulting mass (or the server computes it from the same formula) |
| `cargo-bay` | Nothing new: stock `ModuleCargoBay` asks an `IScalarModule` for door position, which the Nova module answers | door ramp | – |
| `launch-clamp` | Anchors to the ground; releases on the server's say; stretches the tower mesh | release (a `Separate` whose far side is the ground) | – |
| `crew`, `eva` | Mirrors the server's crew into stock `ProtoCrewMember` for portraits, IVA, hatches | crew per part in the vessel definition | `CrewEva`, `CrewBoard`, `CrewTransfer` (defined, unimplemented) |
| `robotics` | Sets servo targets on joints; reports where they are | target, speed limit, lock, motor state | joint positions for saves (the vessel is not rigid: `PartSnapshot` exists for this); power used |

### 4.3 Keep the stock module running

The current implementation strips everything, and that is the right default: a stock module left on a part will read and write `part.Resources` (now empty), draw PAW buttons, register action groups and hold state Nova does not know about. A module may stay only if all of these hold:

1. **No gameplay state.** No `isPersistant` field that changes in flight. The server does not load or save stock module state, and, worse, *quickload reuses the live part tree* (D6): a kept module would carry its post-save state across the load. This is the architecture's rule for modules ("renders from current state, never from transitions") applied to stock code.
2. **No resources.** No `RequestResource`, no `resHandler`.
3. **No player controls.** No `KSPEvent`, `KSPAction` or `guiActive` field (CLAUDE.md: no PAW controls).
4. **No lookup of a stripped module** by type or index, unless the Nova module can answer for it through the interface stock asks for.

<!-- census:modules-keep -->
| Stock module | Parts | Uses | Work item | Size | Representative parts | What it is, and what happens to it |
|---|---:|---:|---|:-:|---|---|
| `ModuleLiftingSurface` | 49 | 57 | `keep` | S | `HeatShield0`, `HeatShield1`, `HeatShield1p5`, … | lift and drag from airflow; no resources, no persistent state |
| `ModuleColorChanger` | 33 | 36 | `keep` | S | `HeatShield0`, `HeatShield1`, `HeatShield1p5`, … | tints a material; driven by ModuleLight, ModuleAblator or an animation, so it follows whoever replaces those |
| `FlagDecal` | 33 | 74 | `keep` | S | `GrapplingDevice`, `InfraredTelescope`, `Large.Crewed.Lab`, … | paints the mission flag on the part |
| `ModuleMirrorPlacement` | 20 | 20 | `keep` | S | `EquiTriangle0`, `EquiTriangle1`, `EquiTriangle1p5`, … | editor only: flips a model under mirror symmetry |
| `FXModuleLookAtConstraint` | 20 | 20 | `keep` | S | `GearLarge`, `GearMedium`, `GearSmall`, … | aims model pieces at each other (leg pistons, gimbal actuators); no state |
| `ModuleAnimateHeat` | 16 | 16 | `keep` | S | `CircularIntake`, `JetEngine`, `MK1IntakeFuselage`, … | glow from the part's temperature; reads only Part.temperature |
| `ModuleCargoBay` | 16 | 16 | `cargo-bay` | M | `ServiceBay.125.v2`, `ServiceBay.250.v2`, `ServiceModule18`, … | aero/thermal shielding of what is inside; physics only, but tied to a door module by index |
| `ModuleWheelBase` | 14 | 14 | `wheels` | L | `GearFixed`, `GearFree`, `GearLarge`, … | the wheel collider and its physics |
| `ModuleWheelSuspension` | 14 | 14 | `wheels` | L | `GearFixed`, `GearFree`, `GearLarge`, … | spring and damper |
| `ModuleConductionMultiplier` | 9 | 9 | `keep` | S | `MEMLander`, `ScienceBox`, `ServiceBay.125.v2`, … | a constant in stock's part-to-part conduction; no state |
| `ModuleDragModifier` | 9 | 18 | `parachute` | M | `GearLarge`, `GearMedium`, `GearSmall`, … | drag-cube multipliers per parachute state |
| `FlagDecalBackground` | 7 | 7 | `keep` | S | `flagPartFlat`, `flagPartSize0`, `flagPartSize1`, … | the flag parts: a FlagDecal with size variants |
| `ModulePhysicMaterial` | 5 | 5 | `keep` | S | `lGripPad`, `lGripStrip`, `mGripPad`, … | sets the collider's friction; that is all a grip pad is |
| `ModuleWheelBogey` | 4 | 4 | `wheels` | L | `GearLarge`, `GearMedium`, `landingLeg1`, … | bogey alignment on the big gear |
| `FXModuleConstrainPosition` | 3 | 3 | `keep` | S | `GearSmall`, `SmallGearBay`, `turboJet` | pins model pieces together; no state |
| `ModuleWheelLock` | 3 | 3 | `wheels` | L | `landingLeg1`, `landingLeg1-2`, `miniLandingLeg` | locks a leg's suspension when retracted |
<!-- /census:modules-keep -->

Checked against the decompiled source (counts of `[KSPEvent]`, `[KSPAction]`, `guiActive` fields, `isPersistant = true`, and resource calls in each class):

| Module | Events | Actions | PAW fields | Persistent | Resource calls | Verdict |
|---|---:|---:|---:|---:|---:|---|
| `ModuleLiftingSurface` | 0 | 0 | 0 | 0 | 0 | **Keep.** Pure force from airflow. Without it the 41 parts that have it (wings, fins, Mk2 bodies, heat shields, pods) produce no lift. |
| `ModuleAnimateHeat` | 0 | 0 | 0 | 0 | 0 | **Keep.** Reads `Part.temperature`, which stays KSP's. |
| `ModuleConductionMultiplier` | 0 | 0 | 0 | 0 | 0 | **Keep.** A constant in stock's conduction. |
| `FXModuleLookAtConstraint`, `FXModuleConstrainPosition` | 0 | 0 | 0 | 0 | 0 | **Keep.** Model rigging: without them leg pistons and gimbal actuators detach visually. |
| `ModuleMirrorPlacement` | 0 | 0 | 0 | 0 | 0 | **Keep.** Editor only. |
| `ModuleDragModifier` | 0 | 0 | 0 | 0 | 0 | **Keep**, with whatever drives the parachute's drag cubes. |
| `ModuleWheelBogey`, `ModuleWheelLock` | 0 | 0 | 0 | 0 | 0 | **Keep**, but they find the wheel base and deployment by module index (table below). |
| `ModuleCargoBay` | 0 | 0 | 0 | 0 | 0 | **Keep**, but it finds its doors at `DeployModuleIndex` and expects an `IScalarModule` there. |
| `ModuleWheelBase` | 1 | 1 | 0 | 4 | 0 | **Keep, scrubbed.** The wheel collider is not worth reimplementing. Its event and action (auto-friction) must be disabled; its persistent fields are settings, not flight state. |
| `ModuleWheelSuspension` | 1 | 0 | 2 | 6 | 0 | **Keep, scrubbed.** Same. Spring/damper tweakables become definition constants. |
| `FlagDecal`, `FlagDecalBackground` | 2–3 | 0 | 0–5 | 2–4 | 0 | **Keep, scrubbed.** The flag URL is a setting; the mirror/size toggles are editor options that become craft data if anyone wants them. |
| `ModuleColorChanger` | 1 | 1 | 0 | 1 | 0 | **Keep only as a slave.** On every stock part it is driven by another module (`ModuleLight`, `ModuleAblator`, an animation) through `IScalarModule`; standing alone its toggle is a player control. Keep where the Nova module drives it, strip its event. |
| `ModulePhysicMaterial` | 1 | 0 | 0 | 6 | 0 | **Keep, scrubbed** (5 grip pads). The material choice is an editor option: fix it to the default or make it craft data. |
| `ModuleSurfaceFX` | 0 | 0 | 0 | 0 | 0 | Classified KSP-side, but **keepable**: it asks `part.Modules[thrustProviderModuleIndex]` for `IThrustProvider`. If the Nova module implements that and sits at that index, it works unchanged (33 parts). |
| `FXModuleAnimateThrottle` | 0 | 0 | 0 | 1 | 0 | Likewise keepable through `IEngineStatus` (30 engine parts). |
| `FXModuleAnimateRCS` | 0 | 0 | 0 | 0 | 0 | Not keepable: it wants a `ModuleRCS` by type. Reimplement (it is small). |
| `ModulePartVariants` | 0 | 0 | 0 | 1 | 0 | Classified KSP-side (`variants`): keep it as the *mechanism* that swaps meshes, textures and nodes; the choice is the server's. |

For comparison, the ones that must not be kept: `ModuleControlSurface` has 14 actions, 6 PAW fields and 10 persistent fields; `ModuleParachute` 4 events, 2 actions, 6 persistent; `ModuleWheelMotor` 4 actions, 5 persistent and resource calls; `ModuleLight` 6 events, 12 persistent and resource calls. They can still be *used* as the force or animation engine under Nova's control (§11, decision 3), but not left alone.

**Module indices.** Stock modules find each other by position in the part's module list. Stripping changes every position.

<!-- census:indices -->
| Module | Field | Parts | For example |
|---|---|---:|---|
| `ModuleCargoBay` | `DeployModuleIndex` | 16 | `ServiceBay.125.v2`, `ServiceBay.250.v2`, `ServiceModule18`, … |
| `ModuleScienceLab` | `containerModuleIndex` | 1 | `Large.Crewed.Lab` |
| `ModuleSurfaceFX` | `thrustProviderModuleIndex` | 33 | `Clydesdale`, `JetEngine`, `LiquidEngineKE-1`, … |
| `ModuleWheelBogey` | `baseModuleIndex` | 4 | `GearLarge`, `GearMedium`, `landingLeg1`, … |
| `ModuleWheelBogey` | `deployModuleIndex` | 4 | `GearLarge`, `GearMedium`, `landingLeg1`, … |
| `ModuleWheelBrakes` | `baseModuleIndex` | 10 | `GearFixed`, `GearLarge`, `GearMedium`, … |
| `ModuleWheelBrakes` | `statusLightModuleIndex` | 4 | `GearLarge`, `GearMedium`, `GearSmall`, … |
| `ModuleWheelDamage` | `baseModuleIndex` | 14 | `GearFixed`, `GearFree`, `GearLarge`, … |
| `ModuleWheelDeployment` | `baseModuleIndex` | 8 | `GearLarge`, `GearMedium`, `GearSmall`, … |
| `ModuleWheelMotor` | `baseModuleIndex` | 4 | `roverWheel1`, `roverWheel2`, `roverWheelM1-F`, … |
| `ModuleWheelMotorSteering` | `baseModuleIndex` | 1 | `roverWheel3` |
| `ModuleWheelSteering` | `baseModuleIndex` | 7 | `GearFree`, `GearSmall`, `SmallGearBay`, … |
| `ModuleWheelSuspension` | `baseModuleIndex` | 14 | `GearFixed`, `GearFree`, `GearLarge`, … |
<!-- /census:indices -->

**What changes in `Install.TakeOver`.** Today: remove every module, clear resources, add `NovaPartModule`. Proposed:

1. `SimulatedPart` (the server's answer to `ReportInstall`) already tells the client what a part is; it gains nothing for this. The keep-list is a constant in the client: a module's *class* is kept or not, independent of the part.
2. Walk the prefab's modules in order. Remove the ones not on the list. **Put the Nova module at the index of the first removed module that others refer to** (engine, door animation, wheel deployment) rather than at the end, or add inert placeholder modules to preserve positions; then rewrite the kept modules' index fields. Preserving positions is simpler and is what stock's own configs assume.
3. For each kept module, clear `Events`, `Actions` and `Fields[...].guiActive/guiActiveEditor`: a generic scrub, not per module.
4. `prefab.Resources.Clear()` stays. Any kept module that asks for a resource would fail safe (it gets nothing) but the list above has none.
5. The Nova module implements the interfaces stock's kept modules ask for: `IThrustProvider`, `IEngineStatus` (engines), `IScalarModule` (doors, lights, anything animated), `IPartMassModifier` (exists).

**Risks.** A module that looks stateless and is not (state in private fields rebuilt in `OnStart`: fine; state changed by physics and never reset: breaks tree reuse). Stock modules that subscribe to `GameEvents` and act on staging or docking. `OnStart` ordering between a kept module and the Nova module. Each kept class needs one KSP-in-the-loop test that quickloads across a state change. `S` for the mechanism; the testing is where the time goes.

### 4.4 Drop

<!-- census:modules-drop -->
| Stock module | Parts | Uses | Work item | Size | Representative parts | What it is, and what happens to it |
|---|---:|---:|---|:-:|---|---|
| `ModuleTestSubject` | 82 | 82 | `none` | - | `Decoupler.0`, `Decoupler.1`, `Decoupler.1p5`, … | contract part tests; stock contracts are dropped |
| `ModuleDataTransmitter` | 42 | 42 | `comms` | L | `HECS2.ProbeCore`, `HighGainAntenna`, `HighGainAntenna5`, … | CommNet antenna; replaced by Nova's antenna model |
| `ModuleScienceExperiment` | 40 | 58 | `science` | L | `GooExperiment`, `InfraredTelescope`, `MEMLander`, … | stock experiments; replaced by Nova science |
| `ModuleScienceContainer` | 35 | 35 | `science` | L | `HECS2.ProbeCore`, `InflatableAirlock`, `Large.Crewed.Lab`, … | stock data storage; replaced by Nova data storage |
| `ModuleToggleCrossfeed` | 18 | 18 | `none` | - | `Decoupler.0`, `Decoupler.1`, `Decoupler.1p5`, … | crossfeed switch; under D8 propellant reach comes from staging and feed marks |
| `ModuleKerbNetAccess` | 17 | 17 | `comms` | L | `HECS2.ProbeCore`, `Large.Crewed.Lab`, `MpoProbe`, … | KerbNet is dropped with CommNet; nothing replaces it unless the owner wants it |
| `ModuleTripLogger` | 8 | 8 | `eva` | L | `kerbalEVA`, `kerbalEVAFuture`, `kerbalEVASlimSuit`, … | stock's flight log for experience; career state is the server's |
| `ModuleProbeControlPoint` | 6 | 6 | `comms` | L | `MEMLander`, `mk1-3pod`, `mk2LanderCabin`, … | stock's remote-pilot relay rule; Nova comms decides who controls what |
| `ModuleOverheatDisplay` | 4 | 4 | `thermal` | L | `ISRU`, `MiniDrill`, `MiniISRU`, … | a PAW readout; the UI shows server heat |
| `ModuleEnviroSensor` | 4 | 4 | `science` | L | `sensorAccelerometer`, `sensorBarometer`, `sensorGravimeter`, … | a PAW readout of pressure, temperature, gravity, acceleration |
| `ModuleRobotArmScanner` | 3 | 3 | `science` | L | `RobotArmScanner.S1`, `RobotArmScanner.S2`, `RobotArmScanner.S3` | Breaking Ground rover arms: an animated experiment on a surface feature |
| `CModuleFuelLine` | 1 | 1 | `retired` | - | `fuelLine` | fuel lines are out (D8) |
| `ModuleExperienceManagement` | 1 | 1 | `science` | L | `Large.Crewed.Lab` | levels crew up in the lab; crew experience is the server's |
| `ModuleScienceLab` | 1 | 1 | `science` | L | `Large.Crewed.Lab` | the mobile lab |
| `ModuleScienceConverter` | 1 | 1 | `science` | L | `Large.Crewed.Lab` | data to science over time |
<!-- /census:modules-drop -->

| What goes | What replaces it |
|---|---|
| Stock science (`ModuleScienceExperiment` on 46 parts, containers, lab, converter, sensors, robot arms) | Nova science (arch milestone 8). The old design had a data store, the goo canister (samples with mass, exposure by opening) and the thermometer (atmospheric profile, long-term study). Every other experiment part needs a Nova experiment designed for it; until then 19 parts are blocked on `science`, and pods lose crew reports and storage with no loss of function. |
| CommNet (`ModuleDataTransmitter` on 42 parts, `ModuleProbeControlPoint`, `ModuleKerbNetAccess`) | Nova comms: transmit power, gain, rate and reference distance per antenna, links allocated at world level (solver spec §5). All 27 stock command parts carry a `ModuleDataTransmitter` of their own; the old design gave every command part a default antenna the same way. KerbNet has no replacement planned. |
| Crossfeed toggles (`ModuleToggleCrossfeed` on 18 decouplers; `fuelCrossFeed = False` on 37 parts) | D8: reach from staging, with feed marks. Nothing to build per part. |
| Fuel lines (`CModuleFuelLine`) | D8. The `fuelLine` part should be hidden from the editor. It is the one part that never works. |
| Contract hooks (`ModuleTestSubject` on 82 parts), experience (`ModuleTripLogger`, `ModuleExperienceManagement`) | Career state is the server's (D7). Nothing per part. |
| PAW readouts (`ModuleOverheatDisplay`, `ModuleEnviroSensor`'s display) | Topics and the UI. |

### 4.5 Undecided

<!-- census:modules-owner -->
| Stock module | Parts | Uses | Work item | Size | Representative parts | What it is, and what happens to it |
|---|---:|---:|---|:-:|---|---|
| `ModuleCargoPart` | 359 | 359 | `inventory` | L | `AdvancedCanard`, `CanardController`, `CargoStorageUnit`, … | marks a part as storable in an inventory or placeable on EVA; the whole point of the Cargo items, incidental elsewhere |
| `ModuleInventoryPart` | 32 | 32 | `inventory` | L | `CargoStorageUnit`, `ConformalStorageUnit`, `Large.Crewed.Lab`, … | an inventory with slots, volume and mass limits |
| `ModuleAblator` | 8 | 8 | `ablator` | M | `HeatShield0`, `HeatShield1`, `HeatShield1p5`, … | consumes Ablator from KSP's skin temperature: a store the server owns, changed by physics the client owns |
| `ModuleGroundExperiment` | 4 | 4 | `deployed-science` | L | `DeployedGoExOb`, `DeployedIONExp`, `DeployedSeismicSensor`, … | deployed experiment |
| `ModuleGroundPart` | 3 | 3 | `inventory` | L | `groundAnchor`, `groundLight1`, `groundLight2` | a part placed on the ground by a kerbal |
| `ModuleResourceHarvester` | 2 | 2 | `isru` | L | `MiniDrill`, `RadialDrill` | drills Ore from a body |
| `ModuleAsteroidDrill` | 2 | 2 | `isru` | L | `MiniDrill`, `RadialDrill` | drills an asteroid |
| `ModuleCometDrill` | 2 | 2 | `isru` | L | `MiniDrill`, `RadialDrill` | drills a comet |
| `ModuleResourceScanner` | 2 | 2 | `isru` | L | `OrbitalScanner`, `SurfaceScanner` | resource concentration readout |
| `ModuleGPS` | 2 | 2 | `isru` | L | `OrbitalScanner`, `SurfaceScanner` | position and biome readout |
| `ModuleGroundSciencePart` | 2 | 2 | `deployed-science` | L | `DeployedRTG`, `DeployedSolarPanel` | deployed power unit |
| `ModulePartFirework` | 2 | 2 | `firework` | S | `fireworksLauncherBig`, `fireworksLauncherSmall` | fireworks |
| `FlagSite` | 1 | 1 | `eva` | L | `flag` | a planted flag: a vessel of one part with a plaque |
| `SentinelModule` | 1 | 1 | `asteroids` | L | `InfraredTelescope` | maps asteroids for contracts |
| `ModuleOrbitalSurveyor` | 1 | 1 | `isru` | L | `SurveyScanner` | orbital resource survey |
| `ModuleOrbitalScanner` | 1 | 1 | `isru` | L | `SurveyScanner` | the survey's map overlay |
| `ModuleBiomeScanner` | 1 | 1 | `isru` | L | `SurfaceScanner` | surface biome analysis |
| `ModuleAnalysisResource` | 1 | 1 | `isru` | L | `SurfaceScanner` | surface sample readout |
| `ModuleAsteroidAnalysis` | 1 | 1 | `isru` | L | `SurfaceScanner` | asteroid sample |
| `ModuleCometAnalysis` | 1 | 1 | `isru` | L | `SurfaceScanner` | comet sample |
| `ModuleAsteroid` | 1 | 1 | `asteroids` | L | `PotatoRoid` | a procedural asteroid |
| `ModuleAsteroidInfo` | 1 | 1 | `asteroids` | L | `PotatoRoid` | its mass and resources |
| `ModuleAsteroidResource` | 1 | 1 | `asteroids` | L | `PotatoRoid` | its ore content |
| `ModuleComet` | 1 | 1 | `asteroids` | L | `PotatoComet` | a procedural comet |
| `ModuleCometInfo` | 1 | 1 | `asteroids` | L | `PotatoComet` |  |
| `ModuleCometResource` | 1 | 1 | `asteroids` | L | `PotatoComet` |  |
| `ModuleGroundExpControl` | 1 | 1 | `deployed-science` | L | `DeployedCentralStation` | deployed control station |
| `ModuleGroundCommsPart` | 1 | 1 | `deployed-science` | L | `DeployedSatDish` | deployed dish |
<!-- /census:modules-owner -->

These rows are undecided because each is a question of scope or of where a boundary falls, not of technique:

- **`ModuleAblator` (8 heat shields).** Stock computes ablation from skin temperature, which is KSP's part-thermal physics, and subtracts Ablator, which is a resource. Either the client reports consumption (a store the server owns and physics drains, like a part destroyed by physics), or re-entry heating moves to the server (it cannot: it needs the airflow), or Ablator stops being a resource and becomes KSP-side part state that the server only saves. Recommendation in §11.
- **ISRU (7 parts blocked; 11 modules, plus the converter recipes on `ModuleResourceConverter`).** As stock models it: Ore everywhere, a drill, one converter with four recipes, scanners that gate a map overlay, core heat that sets efficiency. Converters are ordinary processes and cheap. Everything else (a resource map per body, scanning, asteroid mining) is a game-design question.
- **Inventories and EVA construction (`ModuleInventoryPart` on 32 parts, `ModuleCargoPart` on 359, ground parts).** Stock 1.11+ lets a kerbal carry parts and build with them. In Nova terms stored parts are mass in a container and construction is a structure change made in flight by the client. Whether Nova has this at all decides 17 parts directly and the 8 deployed-science parts after them.
- **Deployed science (Breaking Ground, 8 parts)**, **asteroids and comets (the Sentinel, plus the 2 hidden body parts)**, **fireworks (2 parts)**: scope.
- **`FlagSite`**: planted flags are vessels in stock.

## 5. Work items

<!-- census:items -->
| Work item | What | Size | Why that size | Needs | Parts blocked on it | Parts touched |
|---|---|:-:|---|---|---:|---:|
| `mass` | Dry mass (structural part) | - | exists |  | 461 | 461 |
| `tank` | Tanks | - | exists |  | 101 | 101 |
| `battery` | Battery | - | exists |  | 34 | 34 |
| `engine` | Engine: one mode, vacuum Isp, throttle | - | exists |  | 44 | 44 |
| `decoupler` | Stack decoupler | - | exists |  | 9 | 9 |
| `command` | Uncrewed command with constant draw | - | exists |  | 12 | 12 |
| `generator` | Constant generator | - | exists |  | 2 | 2 |
| `solar` | Fixed solar panel | - | exists |  | 2 | 2 |
| `fuel-cell` | Fuel cell | - | exists |  | 2 | 2 |
| `defs` | A definition for the part, in what the schema already simulates | S | data only, but a design decision per part: nothing is generated into `data/` (§11) |  | 42 | 42 |
| `keep` | Keep-list: selected stock modules stay on a taken-over prefab | S | a filter in Install.TakeOver plus a PAW/action scrub; the risk is in the list, not the code |  | 32 | 136 |
| `variants` | Part variants chosen on the server, applied in KSP | M | craft field + variant in the structure hash + per-variant mass/cost in the schema; the stock module applies meshes and nodes | `keep` | 0 | 160 |
| `decoupler-radial` | Radial decouplers | S | same server step as a stack decoupler; the joint is the surface attachment, the impulse sideways |  | 6 | 6 |
| `decoupler-omni` | Separators (both joints) and explosive-node choice | S | a split into three vessels; `Separate` already carries resulting vessels |  | 12 | 12 |
| `engine-plate` | Engine plates and dynamic nodes | M | node set chosen per craft (ModuleDynamicNodes), decoupling the node below, a shroud that follows length | `variants`, `jettison` | 13 | 13 |
| `jettison` | Engine shrouds and jettisoned covers | S | shown iff the server says the bottom node is occupied and not yet staged; mesh ejected on the server's say |  | 3 | 35 |
| `engine-atm` | Engine thrust and Isp against pressure | M | Isp curve in the schema, static pressure already in FrameInput; thrust changes with altitude so mass flow becomes a held trajectory value |  | 0 | 44 |
| `engine-fx` | Engine effects, throttle animation, surface FX | M | KSP EFFECTS driven from thrust fraction and ignition state; no stock engine module to ask |  | 0 | 44 |
| `gimbal` | Gimbal | M | needs server-side attitude allocation (arch §5.1); the client only turns transforms | `attitude` | 0 | 25 |
| `attitude` | Attitude allocation on the server | L | one solve across gimbals, RCS, wheels and control surfaces per frame, limited by resources; the old design had it in C# |  | 0 | 0 |
| `alternator` | Alternator | S | an electrical output port on the engine process, proportional to activity |  | 0 | 23 |
| `srb` | Solid boosters | S | throttle locked, no shutdown, thrust curve; propellant private to the part | `defs` | 12 | 12 |
| `ion` | Electric (ion) engine | S | an engine with an electrical input port; the old design also had heat and trips | `defs` | 1 | 1 |
| `multimode` | Several engines or modes in one part | M | schema `[[engine]]` with a mode switch; server picks the active one; FX per mode | `engine-fx` | 2 | 2 |
| `jet` | Air-breathing engines and intakes | L | IntakeAir as a flow with no store whose supply depends on speed, density and intake area each frame; velocity and density thrust curves; spool-up | `engine-atm`, `engine-fx` | 17 | 17 |
| `rcs` | RCS thrusters | M | per-nozzle throttles from allocation, force applied per transform, propellant as a process | `attitude`, `defs` | 5 | 7 |
| `reaction-wheel` | Reaction wheels | M | torque from allocation applied by the client; electrical draw proportional to torque used | `attitude` | 3 | 22 |
| `sas` | SAS levels and autopilot | S | stock's autopilot stays in KSP; the Nova module must supply the SAS level the stripped ModuleSAS/ModuleCommand supplied |  | 1 | 12 |
| `command-full` | Command: hibernation, control points, control loss without power or link | M | control state is server state sent to the client; control points and hibernation are operations |  | 0 | 27 |
| `crew` | Crew aboard: seats, assignment, portraits, IVA, transfer | L | server roster mirrored into stock ProtoCrewMember for portraits/IVA; crewed command; arch milestone 8 |  | 21 | 21 |
| `eva` | EVA: kerbals as vessels, ladders, seats, flags, EVA chute | L | stock KerbalEVA is a part with its own FSM and propellant; crew events are defined but unimplemented | `crew` | 3 | 3 |
| `parachute` | Parachutes | M | armed/deployed/cut is server state; deployment conditions and drag are KSP physics, reported as an event |  | 5 | 9 |
| `deploy` | Deployable parts and generic animations | M | one server ramp (solver §6.3) per deployable, rendered by sampling the animation; covers antennas, booms, bays, ladders, drills |  | 42 | 45 |
| `solar-deploy` | Deployable and tracking solar panels | M | deploy ramp, sun tracking and exposure; breakage in airflow is a client event | `deploy` | 9 | 9 |
| `light` | Lights | S | an on/off load on the server; Unity light and emissive from state |  | 12 | 12 |
| `thermal` | Heat as a resource: radiators, core heat | L | solver trajectories (first-order approach) and a heat bus; old design had RTG/NTR/ion/radiator on it |  | 10 | 11 |
| `ablator` | Ablative heat shields | M | ablation is driven by KSP's skin temperature each frame; the store is the server's: a client-reported consumption | `defs` | 8 | 8 |
| `control-surface` | Control surfaces and airbrakes | M | stock module computes lift; deflection demand and deploy state must come from the server | `keep`, `attitude` | 25 | 25 |
| `cargo-bay` | Cargo and service bays (aero shielding, doors) | M | stock ModuleCargoBay stays for shielding but finds its door module by index | `keep`, `deploy` | 16 | 16 |
| `fairing` | Procedural fairings | L | shape is craft data on the server, mesh and shielding in KSP, mass from the shape, ejection as a staged split of panels | `keep`, `jettison` | 5 | 6 |
| `strut` | Struts (a joint between two parts) | M | the target is structure: it belongs in the craft document and the structure hash |  | 1 | 2 |
| `legs` | Landing legs | M | stock wheel physics stays; deploy state from the server; broken state is a client event | `keep`, `deploy` | 3 | 3 |
| `wheels` | Wheels and landing gear: motors, steering, brakes | L | motor power depends on wheel speed each frame; steering/brake input; damage and repair | `keep`, `deploy` | 11 | 11 |
| `docking` | Docking ports | L | acquire forces and the joint in KSP, `VesselsDocked` and undock-as-`Separate` on the protocol; old design reimplemented ModuleDockingNode in 622 lines |  | 7 | 7 |
| `grapple` | The claw | L | docking to an arbitrary surface point; the attach node is created at runtime | `docking`, `deploy` | 2 | 2 |
| `launch-clamp` | Launch clamps | M | a ground anchor that is a part of the vessel until staged, then a debris vessel fixed to the pad; a generator while attached |  | 1 | 1 |
| `comms` | Nova comms: antennas, links, control over a link | L | world-level allocation (solver §5); replaces CommNet |  | 11 | 41 |
| `science` | Nova science: experiments, storage, lab | L | replaces stock R&D science; old design had two experiments and a data store |  | 19 | 38 |
| `inventory` | Inventories, cargo parts, EVA construction | L | parts as stored items with mass; building in flight is a structure change by a kerbal | `eva` | 17 | 31 |
| `deployed-science` | Breaking Ground deployed surface science | L | ground-placed parts as vessels with their own power and comms cluster | `inventory`, `science`, `comms` | 8 | 8 |
| `isru` | Resource harvesting and conversion | L | converters are plain processes; drills need a resource map, scanners and thermal efficiency | `thermal`, `deploy`, `defs` | 7 | 7 |
| `resource-ops` | Player resource operations: transfer, drain valve, dump | S | a drain is a process into a vent (solver §3.4); transfer is a timed edge |  | 1 | 4 |
| `robotics` | Breaking Ground robotics | L | servo targets are server state, joints are KSP physics; the structure is no longer rigid, so snapshots and reuse change | `keep` | 22 | 22 |
| `firework` | Fireworks launchers | S | a counter and an effect |  | 2 | 2 |
| `asteroids` | Asteroids, comets and the Sentinel telescope | L | procedural bodies as vessels; discovery; resource content |  | 1 | 1 |
| `life-support` | Life support (Nova's own; no stock module) | L | decision D10; cabin atmosphere, regulators, scrubbers (solver §3.4) | `crew` | 0 | 21 |
| `none` | Nothing to build | - | the function is gone or replaced by a decision already taken |  | 0 | 0 |
| `retired` | Retired by decision D8 | - | no fuel lines |  | 1 | 1 |
| `unclassified` | A module this matrix has no row for (another mod's) | - | only on an install with other mods: stock has none |  | 0 | 0 |
<!-- /census:items -->

`attitude` blocks no part by itself and is the largest single dependency: gimbal, RCS, reaction wheels and (optionally) control surfaces all wait on it. The architecture already assigns it to the server (§5.1, "Not computed yet").

## 6. Part-level view and ordering

This section orders the *work items* by how much of stock's behaviour each covers. It is not a schedule of which parts become Nova parts: that takes a design for each part (§11, decision 1; the backlog is §1.3). Read "works" below as "its stock behaviour would be covered", and the `defs` item as "a definition exists", however it came to.

The per-part table is appendix A (all 483). To ask "how many parts work if we build X, Y, Z":

```
just stock-census --with keep,defs,attitude,gimbal,reaction-wheel,rcs
```

prints the count, and what the remaining parts are blocked on.

### 6.1 Proposed milestones

<!-- census:milestones -->
| After | Adds | Parts whose stock behaviour is covered ("work") | … complete | … of the 144 with a Nova design: work | … complete | Newly working | Newly working, by category |
|---|---|---:|---:|---:|---:|---:|---|
| **S0** Today: what the server already simulates | (exists) | 165 | 52 | 67 | 19 | 165 | Aero 15, Coupling 7, Electrical 10, Engine 24, FuelTank 39, Pods 11, Propulsion 14, Structural 44, Utility 1 |
| **S1** Airframe: definitions for parts that need nothing else, kept stock aero/visual modules, all decouplers | `defs`, `keep`, `decoupler-radial`, `decoupler-omni`, `jettison`, `strut`, `variants` | 224 | 183 | 82 | 52 | 59 | Aero 20, Coupling 9, Engine 1, FuelTank 13, Pods 1, Propulsion 2, Structural 6, Utility 7 |
| **S2** Uncrewed orbital rocket with attitude control: gimbal, reaction wheels, RCS, SAS, SRBs, atmosphere, effects, parachute, clamps | `engine-atm`, `engine-fx`, `attitude`, `gimbal`, `alternator`, `srb`, `reaction-wheel`, `rcs`, `sas`, `command-full`, `parachute`, `launch-clamp`, `ablator`, `resource-ops` | 257 | 243 | 99 | 86 | 33 | Control 9, Engine 10, FuelTank 2, Structural 1, Thermal 5, Utility 6 |
| **S3** Crewed capsules and payloads: pods, EVA, fairings, bays, engine plates | `crew`, `eva`, `deploy`, `fairing`, `cargo-bay`, `engine-plate` | 296 | 266 | 109 | 86 | 39 | Coupling 5, Payload 15, Pods 16, Thermal 1, Utility 2 |
| **S4** Probes: deployable solar, lights, legs, ion, thermal, comms, science | `solar-deploy`, `light`, `legs`, `ion`, `thermal`, `comms`, `science` | 343 | 327 | 138 | 128 | 47 | Communication 9, Electrical 9, Engine 1, Ground 3, Payload 1, Science 12, Thermal 6, Utility 6 |
| **S5** Spaceplanes and rovers: control surfaces, jets, multi-mode engines, wheels | `control-surface`, `jet`, `multimode`, `wheels` | 394 | 378 | 138 | 128 | 51 | Aero 34, Engine 6, Ground 11 |
| **S6** Stations: docking, claw, life support, inventories | `docking`, `grapple`, `life-support`, `inventory` | 420 | 420 | 144 | 144 | 26 | Cargo 12, Coupling 9, Science 1, Utility 4 |
| **S7** ISRU, robotics, deployed science, asteroids, fireworks | `isru`, `robotics`, `deployed-science`, `asteroids`, `firework` | 460 | 460 | 144 | 144 | 40 | Cargo 8, Robotics 22, Science 4, Utility 6 |

Of 461 player parts. "Works": every need that would leave the part unable to do its job is built. "Complete": every need is built, looks and secondary functions included. Never working: `fuelLine`.

The milestones count stock behaviour the server would have to cover, part by part. They are not a count of Nova parts: a part is a Nova part only once it has a design (§1.1). The two middle columns are the parts that have one: how many of them the milestone leaves with nothing of stock's blocking behaviour missing, and with nothing of stock's missing at all.
<!-- /census:milestones -->

Why this order, where it departs from "most parts first":

- **S1 is nearly free and unlocks the airframe.** Generated definitions, the keep-list (lift, rigging, flags) and the two decoupler variants are all S. After it a player can build any rocket *shape*: every tank, adapter, nose cone, wing panel, strut and decoupler. Variants are in S1 because 160 parts have them and the editor is unusable for looks without them; they are M.
- **S2 is the first vessel worth flying:** attitude control is the long pole (L), and gimbal, wheels, RCS and SAS are useless without one another. SRBs, atmospheric Isp, effects, parachutes and clamps make a launch from Kerbin and a recovery real. The heat shield is here because an uncrewed return needs it.
- **S3 puts crew before probes' instruments.** Crew is L and gates 21 parts including every pod. It could swap with S4 if comms and science are ready first; the two are independent.
- **S4 collects what a probe needs to be a probe:** deployable solar, antennas, experiments, legs. Comms and science are each L and are arch milestone 8: this milestone is mostly waiting on them, and its part count (47) is the argument for starting their design early.
- **S5 (spaceplanes, rovers) is 51 parts for four items (two L, two M)**, the best ratio after S1, but nothing else depends on it.
- **S6 and S7** are stations and the expansions. Life support is in S6 because that is where it starts to matter; no stock part is blocked on it.

### 6.2 Greedy ordering, for comparison

<!-- census:greedy -->
| Step | Build (with what it needs) | Sizes | Newly working | Working |
|---:|---|---|---:|---:|
| 1 | `keep` | S | 32 | 197 |
| 2 | `defs` | S | 17 | 214 |
| 3 | `srb` | S | 12 | 226 |
| 4 | `decoupler-omni` | S | 6 | 232 |
| 5 | `light` | S | 6 | 238 |
| 6 | `decoupler-radial` | S | 3 | 241 |
| 7 | `attitude`, `control-surface` | L M | 25 | 266 |
| 8 | `deploy`, `solar-deploy` | M M | 12 | 278 |
| 9 | `cargo-bay` | M | 8 | 286 |
| 10 | `jettison` | S | 2 | 288 |
| 11 | `firework` | S | 2 | 290 |
| 12 | `rcs` | M | 5 | 295 |
| 13 | `parachute` | M | 5 | 300 |
| 14 | `ablator` | M | 5 | 305 |
| 15 | `crew` | L | 15 | 320 |
| 16 | `engine-plate`, `robotics`, `variants` | M L M | 25 | 345 |
| 17 | `science` | L | 12 | 357 |
| 18 | `wheels` | L | 11 | 368 |
| 19 | `comms` | L | 10 | 378 |
| 20 | `ion` | S | 1 | 379 |
| 21 | `engine-atm`, `engine-fx`, `jet` | M M L | 15 | 394 |
| 22 | `reaction-wheel` | M | 3 | 397 |
| 23 | `sas` | S | 1 | 398 |
| 24 | `legs` | M | 3 | 401 |
| 25 | `eva`, `inventory` | L L | 18 | 419 |
| 26 | `resource-ops` | S | 1 | 420 |
| 27 | `deployed-science` | L | 8 | 428 |
| 28 | `docking` | L | 7 | 435 |
| 29 | `isru`, `thermal` | L L | 13 | 448 |
| 30 | `multimode` | M | 2 | 450 |
| 31 | `fairing` | L | 5 | 455 |
| 32 | `strut` | M | 1 | 456 |
| 33 | `launch-clamp` | M | 1 | 457 |
| 34 | `grapple` | L | 2 | 459 |
| 35 | `asteroids` | L | 1 | 460 |

Greedy by parts newly working per unit of size (S = 1, M = 3, L = 9), each item taken with whatever it needs. It counts parts, not gameplay.
<!-- /census:greedy -->

The greedy order confirms the cheap wins (`keep`, `defs`, `srb`, the decouplers, `light`) and shows that after them nothing small unlocks more than a handful of parts: the remaining count is held by a dozen L items of 5–25 parts each.

## 7. What the part schema lacks

Counted from the configs:

<!-- census:schema -->
| Fact of the stock configs the schema cannot state | Count |
|---|---:|
| Engine modules on player parts | 46 |
| … whose `atmosphereCurve` gives a different Isp at 1 atm | 39 |
| … with a velocity curve (`velCurve`) or density curve (`atmCurve`) | 7 |
| … with `throttleLocked` (solid boosters) | 12 |
| … with `allowShutdown = False` | 11 |
| … with a thrust curve against propellant left | 0 |
| … with `minThrust` > 0 | 0 |
| … with spool-up (`useEngineResponseTime`) | 16 |
| … burning ElectricCharge or IntakeAir | 8 |
| … with a thrust transform not named `thrustTransform` | 1 |
| Parts with more than one engine module | 2 |
| Gimbal modules | 26 |
| … with per-axis ranges (`gimbalRangeXP` …) | 0 |
| Parts with two gimbal modules | 1 |
| Alternators | 24 |
| RCS modules | 7 |
| Reaction wheels | 22 |
| Parts with `CrewCapacity` > 0 | 21 |
| Parts whose variants change mass | 12 |
| Parts whose variants move attach nodes | 20 |
| Parts with a resource that does not start full | 6 |
| Parts holding a resource that cannot be pumped (SolidFuel, Ablator) | 20 |
| Decouplers with `isOmniDecoupler` | 12 |
| Decouplers whose `explosiveNodeID` is not `top` | 13 |
| Solar panels that unfold or track | 9 |
| Solar panels `[solar]` covers (fixed, no animation) | 2 |
| Parts with `TechRequired`, `entryCost` and `cost` (career) | 461 |
<!-- /census:schema -->

### 7.1 What the port of the old design added

The old design's data needed more than the schema had, and the schema now states all of it (`crates/nova-server/src/defs.rs`, whose head documents every key). Nothing of it is simulated beyond what was simulated before; it is read strictly, kept, and listed (§1.2).

| Added | For |
|---|---|
| `[tank_volume]`: `volume_l`, `max_rate_l_per_s`, `holds` | A tank as a volume the craft divides (§3.2). Checked against the `[[tank]]` slices and their insulation. |
| `[[resource]]`: `abbreviation`, `boiloff_per_day`, `boiling_point_k`, `latent_heat_j_per_kg` | The old registry's facts. `boiloff_per_day` is simulated (as `boiloff_per_s` was). |
| `[engine]`: `class`, `chemistry`, `[engine.gimbal]` (`range_deg`, `transform`) | The old `engineClass`, the `novaChemistry` tag, `gimbalRange` and the inherited `gimbalTransformName`. |
| `[ion_engine]` | The old ion-thruster model, whole. (The old nuclear engine is not carried over: §1.3.) |
| `[rcs]`, `[reaction_wheel]`, `[probe]`, `crew_capacity` | Attitude hardware, the probe's stored-command ledger and SAS level, seats. |
| `[battery] max_rate_w`, `[load] test_power_w` | The old battery's rate limit; the command module's switchable test load. |
| `[solar]`: `tracking`, `sun_transform`, `deploy_animation`, `retractable` | Deployable and tracking panels. |
| `[rtg]` | The old RTG: decay and heat. Its `power_w` is simulated as a constant generator. |
| `[fuel_cell]`: `manifold_l`, `manifold_refill_l_per_s` | The old cell's internal reactant buffer. |
| `[decoupler]`: `explosive_node`, `[[decoupler.crossfeed]]` | Which joint goes; the old per-decoupler crossfeed list, which D8 replaces. |
| `[antenna]`, `[docking_port]`, `[data_storage]`, `[light]`, `[thermometer]`, `[mystery_goo]`, `[landing_leg]`, `[radiator]` | One table per old module. |
| `[effects]` | The Waterfall plume template the old patches named for two engines. |

A complete tank, as ported (`data/Parts/Stock/fuelTank.toml`):

```toml
part = "fuelTank"
dry_mass_kg = 250          # stock's mass: the patch leaves it alone

# Stock holds 180 units of LiquidFuel and 220 units of Oxidizer (2000 kg); this
# holds 800 L of RP-1 and 1200 L of Liquid Oxygen (2080 kg).
[tank_volume]
volume_l = 2000
max_rate_l_per_s = 1000    # in or out, shared by the slices

[[tank]]
resource = "RP-1"
capacity_l = 800

[[tank]]
resource = "Liquid Oxygen"
capacity_l = 1200
```

### 7.2 What it still lacks

Proposed further additions. None of these is made. One file is shown with every proposal at once; the numbers in the new tables are illustrative, the counts in the comments are from the table above. Where §7.1 has since added a table under another name (`[engine.gimbal]`, `[rcs]`, `[reaction_wheel]`, `crew_capacity`, `explosive_node`, the solar attributes), the added form is the one in force and what remains proposed is the rest: per-engine tables and modes, pressure and velocity curves, throttle limits, alternators, tanks that start part-full or are private to their part, intakes, the command table, deployables as things of their own, lights' and parachutes' attributes, variants, career data.

```toml
part = "liquidEngine2.v2"
dry_mass_kg = 1500
crew_capacity = 0                 # NEW. Seats. (21 parts)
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
tracking = true                   # NEW. (9 panels unfold or track; 2 are covered today)
pivot = "sunPivot"
deploy = "panels"                 # gated by a [deploy]

[light]                           # NEW. (ModuleLight is on 14 parts)
power_w = 40

[parachute]                       # NEW. (5 + the kerbal's)
min_pressure_atm = 0.04
deploy_altitude_m = 1000
semi_deployed_drag = 1
deployed_drag = 500               # or leave drag to the stock drag cubes (§11)

[[variant]]                       # NEW. Only variants that change simulation facts. (12 change mass, 7 cost)
name = "Bare"
dry_mass_kg = -100                # delta, as stock states it
cost = -50
```

Notes on what is deliberately not in the list:

- **Attach nodes** stay out of part files (D20): KSP reports them. The census agrees this is necessary: 41 player parts take nodes from model transforms, variants or modules; 405 give them in the config alone, and 15 have none (table in appendix B).
- **Drag cubes** stay KSP's. Headless is fine: all 461 player parts have cubes cached in this install's `PartDatabase.cfg` (written by an earlier run with graphics) and 53 give one in their config. A *fresh* install started with `-nographics` cannot render cubes for the other 408 and will compute wrong drag; the harness should check that the cache exists (it lists 509 entries here).
- **`physicsless`.** 45 player parts are `PhysicsSignificance = 1`: KSP gives them no rigid body and adds their mass to the parent. The server states each part's mass through `IPartMassModifier`; whether stock then moves a physicsless part's Nova-stated mass to its parent correctly is untested (§12). If not, the server needs the flag to fold the mass in itself.
- **Crossfeed, `fuelCrossFeed`**: replaced by staging-derived reach (D8).
- **Temperature limits** (`maxTemp`, `skinMaxTemp`), crash tolerance, breaking forces: KSP physics; they stay in the `PART` config.
- **`stand_in`** stays in the format for provisional values; no shipped definition uses it now.

## 8. What the protocols lack

**Control channel (`proto/nova_control.proto`).**

| Gap | Proposal |
|---|---|
| `SimulatedPart` carries `command` and one `thrust_transform` | It is the stand-in for a client-side module config. It needs, per part: gimbal transform and range, RCS transform, SAS level, deployables (name, animation), light, shroud transform (`jettisonName`), wheel/leg presence, which stock modules to keep if that is ever per part. Either grow it into a proper `PartPresentation` message or have the client read the same TOML (it ships in `GameData/Nova/Data`). Recommendation: send it; one reader, one source. |
| `PartOutput` has mass, thrust, and three zero fields | Fill `gimbal`, `rcs_throttles`, `wheel_torque` (`attitude`). Add: `repeated Ramp deploy` (by deployable index), `bool lit`, `uint32 flags` (ignited, flamed-out, shroud present, chute armed/cut), motor torque limit. Thrust per engine when a part has several. |
| `Controls` has throttle, attitude, RCS translation | Add: SAS on/mode (so it is saved), RCS enabled, brakes, gear and lights *as inputs, not state* (the server owns the state), wheel throttle and steer, the active control point. Stock action groups are replaced (D7), so the keys become commands. |
| `VesselInput` has kinematics, situation, static pressure | Add: Mach or airspeed and air density (for jets, intakes, and atmospheric Isp at the part's pressure), dynamic pressure. Per part where it matters: sun exposure for panels (§12), power drawn by wheel motors, ablation mass lost. |
| Events | Add: `ParachuteState(part, state)`, `DeployableBroken(part)`, `WheelBroken(part)` / `Repaired`, `AblatorConsumed` if not per frame, `StrutBroken`. Implement `CrewEva`, `CrewBoard`, `CrewTransfer`. `VesselsDocked` needs a variant for the claw (no port on the far side). |
| Directives | `Separate` needs an impulse direction (radial decouplers push sideways) and up to two joints (separators). Undock, fairing jettison and clamp release are `Separate`s with a `kind`. A "discard cosmetic debris" note for shrouds and fairing panels, which must not become vessels. |
| `DesiredVessel` / the structure | Per part: variant name, node set (engine plates), strut targets, fairing cross-sections, crew aboard, deploy states at materialise time (so a reused or rebuilt tree shows panels out without animating). The structure hash must cover variant, node set and struts. |
| `ReportInstall` | Variants are reported only where they move nodes. For `variants` the server needs every variant's name (to validate a craft) and, for engine plates, each `ModuleDynamicNodes` set. |
| `Launch(craft, site, crew)` | Crew exists in the message; the server ignores it today. |

**Topic channel (`proto/nova_topics.proto`).** It has tanks, power and structure. Each work item that adds player-visible state adds a per-vessel topic and its operations: engines (mode, ignition, gimbal lock, thrust limiter), attitude (RCS/SAS state, wheel saturation), deployables (one topic for everything that opens, with `SetDeployed`), lights, parachutes (arm, cut, settings), decouplers and staging (the stage stack itself, and feed marks), docking ports, crew and seats, thermal, comms, science, converters. The pattern is settled by tanks and power; nothing structural is missing. Two things are: an **action-group replacement** (an operation that applies one command to a set of parts, since the PAW and stock groups are gone), and **editor-time** versions of every setting (the craft document, arch §9), which no topic carries yet.

## 9. Could stock's configs be restated mechanically? (analysis only)

**Nothing here is a plan to generate definitions.** By the rule of §11, a part has a definition only when it has been designed, and `data/` holds no generated file. This section keeps the earlier analysis because it measures something useful: how much of stock's parts the *simulated subset* of the schema could already express, which sizes the gap between "has a design" and "could have one cheaply".

The generator (`crates/stock-census/src/gen.rs`) restates stock's own configs: tonnes → kg, kN → N, one ElectricCharge → 1 kJ, one resource unit → one litre of stock's own resource, `ejectionForce` kN → N·s as `× 10` per side (stock applies the force for one 0.02 s frame, half to each side: `ModuleDecouple.cs`, `ModuleAnchoredDecoupler.cs`). Those are stock's numbers, not Nova's design: its tanks hold LiquidFuel and Oxidizer. Its output goes to `target/stock-census/generated/` and is read back through `nova_server::defs::read` in the same run, to check that the schema can say it.

<!-- census:generator -->
| Category | Complete | Functional | Not written | Total |
|---|---:|---:|---:|---:|
| Aero | 3 | 12 | 54 | 69 |
| Cargo | 0 | 0 | 20 | 20 |
| Communication | 0 | 0 | 9 | 9 |
| Control | 0 | 0 | 9 | 9 |
| Coupling | 0 | 7 | 23 | 30 |
| Electrical | 9 | 1 | 9 | 19 |
| Engine | 0 | 25 | 17 | 42 |
| FuelTank | 29 | 20 | 6 | 55 |
| Ground | 0 | 0 | 14 | 14 |
| Payload | 0 | 0 | 16 | 16 |
| Pods | 0 | 12 | 16 | 28 |
| Propulsion | 2 | 14 | 0 | 16 |
| Robotics | 0 | 0 | 22 | 22 |
| Science | 0 | 0 | 17 | 17 |
| Structural | 17 | 27 | 7 | 51 |
| Thermal | 0 | 0 | 12 | 12 |
| Utility | 1 | 0 | 31 | 32 |
| **All** | **61** | **118** | **282** | **461** |

Complete (61): dry mass only 19; with tanks 31; battery 7; engine 0; decoupler 2; command 0; generator 0; solar 2; fuel cell 2.

Functional (118): dry mass only 39; with tanks 37; battery 12; engine 25; decoupler 7; command 12; generator 1; solar 0; fuel cell 0.

What the functional ones lose, by work item: `variants` 85, `keep` 33, `engine-atm` 25, `engine-fx` 25, `gimbal` 20, `jettison` 17, `alternator` 16, `command-full` 12, `comms` 12, `sas` 11, `reaction-wheel` 8, `science` 4, `thermal` 1.

Why the rest are not written (a part can have several reasons): `deploy` 42, `keep` 32, `control-surface` 25, `robotics` 22, `crew` 21, `science` 19, `inventory` 17, `jet` 17, `cargo-bay` 16, `engine-plate` 13, `decoupler-omni` 12, `light` 12, `srb` 12, `comms` 11, `wheels` 11, `thermal` 10, `solar-deploy` 9, `ablator` 8, `deployed-science` 8, `docking` 7, `isru` 7, `decoupler-radial` 6, `fairing` 5, `parachute` 5, `rcs` 5, `eva` 3, `jettison` 3, `legs` 3, `reaction-wheel` 3, schema: a resource that does not start full 3, `firework` 2, `grapple` 2, `multimode` 2, `asteroids` 1, `ion` 1, `launch-clamp` 1, `resource-ops` 1, `retired` 1, `sas` 1, `strut` 1.

<details><summary>The 61 complete ones</summary>

`FuelCell`, `FuelCellArray`, `LgRadialSolarPanel`, `MK1Fuselage`, `Mk1FuselageStructural`, `RCSFuelTank`, `Size3.Size4.Adapter.01`, `Size4.EngineAdapter.01`, `Size4.Tank.01`, `Size4.Tank.02`, `Size4.Tank.03`, `Size4.Tank.04`, `adapterEngines`, `adapterMk3-Mk2`, `adapterMk3-Size2`, `adapterMk3-Size2Slant`, `adapterSize2-Mk2`, `adapterSize2-Size1`, `adapterSize2-Size1Slant`, `adapterSize3-Mk3`, `batteryBank`, `batteryBankLarge`, `batteryBankMini`, `batteryPack`, `ksp.r.largeBatteryPack`, `ladder1`, `miniFuelTank`, `miniFuselage`, `mk3FuselageLF.100`, `mk3FuselageLF.25`, `mk3FuselageLF.50`, `mk3FuselageLFO.100`, `mk3FuselageLFO.25`, `mk3FuselageLFO.50`, `mk3FuselageMONO`, `monopropMiniSphere`, `noseconeTiny`, `noseconeVS`, `radialRCSTank`, `rcsTankMini`, `rcsTankRadialLong`, `rocketNoseConeSize4`, `smallHardpoint`, `solarPanels5`, `stackPoint1`, `stationHub`, `structuralIBeam1`, `structuralIBeam2`, `structuralIBeam3`, `structuralMiniNode`, `structuralPanel1`, `structuralPanel2`, `structuralPylon`, `strutCube`, `strutOcto`, `trussAdapter`, `trussPiece1x`, `trussPiece3x`, `xenonTank`, `xenonTankLarge`, `xenonTankRadial`

</details>

<details><summary>The 118 functional ones</summary>

`Decoupler.0`, `Decoupler.1`, `Decoupler.1p5`, `Decoupler.2`, `Decoupler.3`, `Decoupler.4`, `EquiTriangle0`, `EquiTriangle1`, `EquiTriangle1p5`, `EquiTriangle2`, `FanShroud.01`, `FanShroud.02`, `FanShroud.03`, `HECS2.ProbeCore`, `LiquidEngineKE-1`, `LiquidEngineLV-T91`, `LiquidEngineLV-TX87`, `LiquidEngineRE-I2`, `LiquidEngineRE-J10`, `LiquidEngineRK-7`, `LiquidEngineRV-1`, `MpoProbe`, `MtmStage`, `Panel0`, `Panel1`, `Panel1p5`, `Panel2`, `RCSTank1-2`, `Rockomax16.BW`, `Rockomax32.BW`, `Rockomax64.BW`, `Rockomax8BW`, `SSME`, `Size.1.5.Cone`, `Size1p5.Monoprop`, `Size1p5.Size0.Adapter.01`, `Size1p5.Size1.Adapter.01`, `Size1p5.Size1.Adapter.02`, `Size1p5.Size2.Adapter.01`, `Size1p5.Strut.Decoupler`, `Size1p5.Tank.01`, `Size1p5.Tank.02`, `Size1p5.Tank.03`, `Size1p5.Tank.04`, `Size2LFB.v2`, `Size3AdvancedEngine`, `Size3EngineCluster`, `Size3LargeTank`, `Size3MediumTank`, `Size3SmallTank`, `Size3To2Adapter.v2`, `Triangle0`, `Triangle1`, `Triangle1p5`, `Triangle2`, `Tube1`, `Tube1p5`, `Tube2`, `Tube3`, `Tube4`, `adapterLargeSmallBi`, `adapterLargeSmallQuad`, `adapterLargeSmallTri`, `adapterSmallMiniShort`, `adapterSmallMiniTall`, `airplaneTail`, `airplaneTailB`, `engineLargeSkipper.v2`, `externalTankCapsule`, `externalTankRound`, `externalTankToroid`, `fuelTank`, `fuelTank.long`, `fuelTankSmall`, `fuelTankSmallFlat`, `largeAdapter`, `largeAdapter2`, `liquidEngine.v2`, `liquidEngine2-2.v2`, `liquidEngine2.v2`, `liquidEngine3.v2`, `liquidEngineMainsail.v2`, `liquidEngineMini.v2`, `microEngine.v2`, `mk2.1m.AdapterLong`, `mk2.1m.Bicoupler`, `mk2DroneCore`, `mk2Fuselage`, `mk2FuselageLongLFO`, `mk2FuselageShortLFO`, `mk2FuselageShortLiquid`, `mk2FuselageShortMono`, `mk2SpacePlaneAdapter`, `noseCone`, `noseConeAdapter`, `nuclearEngine`, `omsEngine`, `pointyNoseConeA`, `pointyNoseConeB`, `probeCoreCube`, `probeCoreHex.v2`, `probeCoreOcto.v2`, `probeCoreOcto2.v2`, `probeCoreSphere.v2`, `probeStackLarge`, `probeStackSmall`, `radialEngineMini.v2`, `radialLiquidEngine1-2`, `rocketNoseCone.v3`, `rocketNoseConeSize3`, `roverBody.v2`, `rtg`, `smallRadialEngine.v2`, `stackBiCoupler.v2`, `stackQuadCoupler`, `stackTriCoupler.v2`, `standardNoseCone`, `toroidalAerospike`

</details>
<!-- /census:generator -->

- **Complete** means: everything the part does in stock could be said in the simulated subset of the schema. They are plain tanks, batteries, the two fuel cells, the two fixed solar panels, and structural parts with no module, or only `ModuleCargoPart`/`ModuleTestSubject`.
- **Functional** means: what could be said is right as far as it goes and the part would do its job, with listed losses.
- It does **not** write: anything with a blocking need that does not exist (the list above), a tank that starts empty, an engine with two modules or one that burns ElectricCharge or IntakeAir, crewed command, any part KSP does not offer the player.

What this says about the backlog (§1.3): of the 300 player parts with no design, the structural ones, the adapters, the nose cones and the Making History tanks need nothing the server lacks, only a design decision (for a structural part: that its mass is stock's). Three cautions apply to designing them, as they do to the parts already ported:

1. **Lift.** A taken-over part loses every stock module, kept-class ones included, until the keep-list exists (§4.3): Mk2 fuselages and adapters lose body lift, engines and legs lose model rigging, nose cones lose heat glow. Do the keep-list (S) before anything a spaceplane is built from.
2. **Variants.** What a part with model-switching variants looks like once `ModulePartVariants` is off its prefab is not known without running the game (§12): 51 player parts switch model objects, and many ported parts are among them.
3. **Physicsless parts.** Mass is the one thing the server states for a part with no component, and for the 45 `PhysicsSignificance = 1` parts that path is unverified.

## 10. What the old design's data got wrong or left half-done

The converter checks each patch against the part it patches, and the server's reader checks every file it writes. 223 parts were ported mechanically; none needed a hand port; two were dropped by decision (§1.3).

### 10.1 Scaling errors, corrected

The owner's instruction: correct what is a scaling error or an inconsistency against the old design's own rules; do not touch design choices. The rules were inferred from the data and each is followed by most of it:

| Rule | Followed in the old data | Exceptions, corrected |
|---|---|---|
| An LF/Ox tank is **5 L per stock unit** (stock's own `volume`), 40 % RP-1 and 60 % oxygen | 53 of 55 tanks | The Twin-Boar, both models: 1 L per unit (units read as litres) |
| A monopropellant tank is **4 L of hydrazine per stock unit** (stock's mass exactly) | 7 of 13 | The Mk2 and Mk3 monopropellant fuselages and ReStock Plus's three RCS tanks at 5 L per unit (25 % over); ReStock Plus's Mk2 pod at 1 L per unit |
| A battery holds **9 kJ per stock unit of ElectricCharge**, and charges or discharges in an hour (`maxRate` = capacity ÷ 3600 s) | The rate: all five battery parts and the MPO probe, 6 of 33. The hour: all 33 | The other 27, pods and cores, at eleven different rates from 0.9 to 60 kJ per unit. No patch comments on its battery, so none was taken to be deliberate; each keeps the hour |
| A reaction wheel draws **50 W per kN·m** of torque, averaged over its axes | 24 of 27 | ReStock Plus's three drone cores, sized from ReStock's own ElectricCharge rate instead |
| A solid booster holds stock's propellant mass at 1.8 kg/L, **rounded up to 5 L** | 12 of 14 | *Not corrected:* ReStock Plus's Castor and Striker are rounded to the nearest 5 L instead (5 L short, under 1 %): rounding, not scale |
| A xenon tank holds stock's mass at 2 kg/L (**0.05 L per unit**) | 3 of 3 | none |
| Dry mass is the part's own | all | none |
| Tank pipe rate is one value per kind (LF/Ox 1000, monopropellant 100, xenon 10 L/s) | all but engines' own tanks, which are sized to the engine | none; a rate is not rescaled with a corrected volume |

One caution on the batteries, which are the largest change here: the old pod and core values are round numbers of watt-hours per class of part (a small core 50 or 100 Wh, a one-seat pod 250 or 500 Wh, the Mk1-3 2500 Wh), which reads more like a deliberate re-spec than like 27 slips. Nothing in the patches says so, and the instruction was to apply one rule without such a comment; the HECS2 (0.9 kJ per unit, a tenth of the battery rule) is the only one that looks like a slip by itself. If the classes were meant, deleting the 27 `BatteryPerCharge` rows of `CORRECTIONS` restores them.

Every value changed, old → new. Each is also written into the head of the definition it changes.

<!-- census:corrections -->
| Part | Corrected: old → new (the rule) |
|---|---|
| `restock-drone-core-0625-1` | battery 180000 J → 90000 J, and its rate 50 W → 25 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 18); reaction wheel power 25 W → 12.5 W (a reaction wheel draws 50 W per kN·m; this one drew 100) |
| `restock-drone-core-1875-1` | battery 360000 J → 180000 J, and its rate 100 W → 50 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 18); reaction wheel power 100 W → 50 W (a reaction wheel draws 50 W per kN·m; this one drew 100) |
| `restock-drone-core-375-1` | battery 1800000 J → 720000 J, and its rate 500 W → 200 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 22.5); reaction wheel power 600 W → 1500 W (a reaction wheel draws 50 W per kN·m; this one drew 20) |
| `restock-fuel-tank-rcs-1875-1` | tank volume 2000 L → 1600 L (a monopropellant tank is 4 L per stock unit; this one was 5); Hydrazine 2000 L → 1600 L (a monopropellant tank is 4 L per stock unit; this one was 5) |
| `restock-fuel-tank-rcs-375-1` | tank volume 8250 L → 6600 L (a monopropellant tank is 4 L per stock unit; this one was 5); Hydrazine 8250 L → 6600 L (a monopropellant tank is 4 L per stock unit; this one was 5) |
| `restock-fuel-tank-rcs-radial-tiny-1` | tank volume 37.5 L → 30 L (a monopropellant tank is 4 L per stock unit; this one was 5); Hydrazine 37.5 L → 30 L (a monopropellant tank is 4 L per stock unit; this one was 5) |
| `restock-mk2-pod` | tank volume 20 L → 80 L (a monopropellant tank is 4 L per stock unit; this one was 1); Hydrazine 20 L → 80 L (a monopropellant tank is 4 L per stock unit; this one was 1); battery 3600000 J → 900000 J, and its rate 1000 W → 250 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `restock-pod-sphere-1` | battery 900000 J → 450000 J, and its rate 250 W → 125 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 18) |
| `restock-pod-sphere-2` | battery 1800000 J → 450000 J, and its rate 500 W → 125 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `restock-pod-sphere-3` | battery 2700000 J → 450000 J, and its rate 750 W → 125 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 54) |
| `HECS2.ProbeCore` | battery 900000 J → 9000000 J, and its rate 250 W → 2500 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 0.9) |
| `Mark1Cockpit` | battery 1800000 J → 450000 J, and its rate 500 W → 125 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `Mark2Cockpit` | battery 1800000 J → 450000 J, and its rate 500 W → 125 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `MtmStage` | battery 18000000 J → 36000000 J, and its rate 5000 W → 10000 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 4.5) |
| `Size2LFB` | tank volume 6400 L → 32000 L (an LF/Ox tank is 5 L per stock unit; this one was 1); RP-1 2560 L → 12800 L (an LF/Ox tank is 5 L per stock unit; this one was 1); Liquid Oxygen 3840 L → 19200 L (an LF/Ox tank is 5 L per stock unit; this one was 1) |
| `Size2LFB.v2` | tank volume 6400 L → 32000 L (an LF/Ox tank is 5 L per stock unit; this one was 1); RP-1 2560 L → 12800 L (an LF/Ox tank is 5 L per stock unit; this one was 1); Liquid Oxygen 3840 L → 19200 L (an LF/Ox tank is 5 L per stock unit; this one was 1) |
| `cupola` | battery 5400000 J → 1800000 J, and its rate 1500 W → 500 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 27) |
| `landerCabinSmall` | battery 2700000 J → 450000 J, and its rate 750 W → 125 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 54) |
| `mk1-3pod` | battery 9000000 J → 1350000 J, and its rate 2500 W → 375 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 60) |
| `mk1pod.v2` | battery 900000 J → 450000 J, and its rate 250 W → 125 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 18) |
| `mk2Cockpit.Inline` | battery 4500000 J → 1350000 J, and its rate 1250 W → 375 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 30) |
| `mk2Cockpit.Standard` | battery 3600000 J → 1350000 J, and its rate 1000 W → 375 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 24) |
| `mk2DroneCore` | battery 900000 J → 2250000 J, and its rate 250 W → 625 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 3.6) |
| `mk2FuselageShortMono` | tank volume 2000 L → 1600 L (a monopropellant tank is 4 L per stock unit; this one was 5); Hydrazine 2000 L → 1600 L (a monopropellant tank is 4 L per stock unit; this one was 5) |
| `mk2LanderCabin.v2` | battery 3600000 J → 900000 J, and its rate 1000 W → 250 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `mk3Cockpit.Shuttle` | battery 9000000 J → 4500000 J, and its rate 2500 W → 1250 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 18) |
| `mk3FuselageMONO` | tank volume 10500 L → 8400 L (a monopropellant tank is 4 L per stock unit; this one was 5); Hydrazine 10500 L → 8400 L (a monopropellant tank is 4 L per stock unit; this one was 5) |
| `probeCoreCube` | battery 180000 J → 45000 J, and its rate 50 W → 12.5 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `probeCoreHex.v2` | battery 360000 J → 90000 J, and its rate 100 W → 25 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `probeCoreOcto.v2` | battery 360000 J → 90000 J, and its rate 100 W → 25 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `probeCoreSphere.v2` | battery 360000 J → 90000 J, and its rate 100 W → 25 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 36) |
| `probeStackLarge` | battery 360000 J → 270000 J, and its rate 100 W → 75 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 12) |
| `probeStackSmall` | battery 180000 J → 135000 J, and its rate 50 W → 37.5 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 12) |
| `roverBody.v2` | battery 900000 J → 1080000 J, and its rate 250 W → 300 W (a battery is 9 kJ per stock unit of ElectricCharge; this one was 7.5) |
<!-- /census:corrections -->

### 10.2 Left half-done

What the converter noticed and did not change:

<!-- census:port-notes -->
254 patch files; 223 parts ported (146 stock, 77 ReStock Plus); 16 removed by `!PART`; 0 patched parts that do not exist.

| Noticed | Parts |
|---|---|
| `NovaProbeModule` (control over a link, SAS level) is on this part alone; every other core has `NovaCommandModule`, which has neither | `probeCoreOcto2.v2` |
| no built-in antenna: `_finalize/internal-antennas.cfg` matches `NovaCommandModule`, and this part has `NovaProbeModule` | `probeCoreOcto2.v2` |
| stock's ElectricCharge (300 units) is left on the part: the old design did not convert it | `FuelCellArray` |
| stock's ElectricCharge (5 units) is removed and nothing of Nova's holds its like | `probeCoreOcto2.v2` |
| stock's ElectricCharge (50 units) is left on the part: the old design did not convert it | `FuelCell` |
| stock's LiquidFuel (18 units) is left on the part: the old design did not convert it | `restock-engine-125-pug` |
| stock's LiquidFuel (45 units) is left on the part: the old design did not convert it | `MpoProbe` |
| stock's MonoPropellant (10 units) is left on the part: the old design did not convert it | `cupola` |
| stock's MonoPropellant (100 units) is left on the part: the old design did not convert it | `mk3Cockpit.Shuttle` |
| stock's MonoPropellant (15 units) is left on the part: the old design did not convert it | `landerCabinSmall`, `mk2Cockpit.Standard` |
| stock's MonoPropellant (25 units) is left on the part: the old design did not convert it | `mk2Cockpit.Inline` |
| stock's MonoPropellant (40 units) is left on the part: the old design did not convert it | `mk2LanderCabin.v2` |
| stock's MonoPropellant (7.5 units) is left on the part: the old design did not convert it | `Mark1Cockpit`, `Mark2Cockpit` |
| stock's MonoPropellant (75 units) is left on the part: the old design did not convert it | `mk2DockingPort` |
| stock's Oxidizer (22 units) is left on the part: the old design did not convert it | `restock-engine-125-pug` |
| stock's Oxidizer (55 units) is left on the part: the old design did not convert it | `MpoProbe` |
| stock's XenonGas (3800 units) is left on the part: the old design did not convert it | `MtmStage` |
| the decoupler lists `ALLOWED_RESOURCE`s (crossfeed through it), which staging-derived reach replaces (D8); kept as `decoupler.crossfeed` | `radialDecoupler`, `radialDecoupler1-2`, `radialDecoupler2` |
| the decoupler names no `explosiveNodeID` (the module's default applies) | `restock-separator-1875-1` |
| the patch removes `RESOURCE[ElectricCharge]`, which the part does not have | `foldingRadLarge`, `foldingRadMed`, `foldingRadSmall`, `radPanelEdge`, `radPanelLg`, `radPanelSm` |

| Stock module removed with nothing of Nova's in its place | Parts | Which |
|---|---:|---|
| `FXModuleAnimateRCS` | 5 | `RCSBlock.v2`, `RCSLinearSmall`, `RCSblock.01.small`, `linearRcs`, `vernierEngine` |
| `ModuleAlternator` | 17 | `restock-engine-125-valiant`, `restock-engine-375-corgi`, `restock-engine-boar`, `restock-engine-caravel-1`, `restock-engine-galleon-1`, `restock-engine-schnauzer-1`, `restock-engine-torch`, `restock-engine-ursa-1`, … |
| `ModuleAnimateGeneric` | 1 | `GooExperiment` |
| `ModuleCargoPart` | 28 | `restock-drone-core-0625-1`, `restock-drone-core-1875-1`, `restock-mk2-pod`, `restock-pod-sphere-1`, `restock-pod-sphere-2`, `restock-pod-sphere-3`, `GooExperiment`, `HECS2.ProbeCore`, … |
| `ModuleConductionMultiplier` | 6 | `restock-mk2-pod`, `restock-pod-sphere-1`, `restock-pod-sphere-2`, `restock-pod-sphere-3`, `mk1-3pod`, `mk1pod.v2` |
| `ModuleCoreHeat` | 1 | `rtg` |
| `ModuleDataTransmitter` | 28 | `restock-drone-core-0625-1`, `restock-drone-core-1875-1`, `restock-drone-core-375-1`, `restock-mk2-pod`, `restock-pod-sphere-1`, `restock-pod-sphere-2`, `restock-pod-sphere-3`, `HECS2.ProbeCore`, … |
| `ModuleGimbal` | 2 | `Clydesdale`, `Thoroughbred` |
| `ModuleInventoryPart` | 13 | `restock-mk2-pod`, `restock-pod-sphere-1`, `restock-pod-sphere-2`, `restock-pod-sphere-3`, `Mark1Cockpit`, `Mark2Cockpit`, `landerCabinSmall`, `mk1-3pod`, … |
| `ModuleLiftingSurface` | 4 | `mk1-3pod`, `mk1pod.v2`, `mk2Cockpit.Inline`, `mk2Cockpit.Standard` |
| `ModuleProbeControlPoint` | 4 | `restock-drone-core-0625-1`, `restock-drone-core-1875-1`, `restock-drone-core-375-1`, `mk1-3pod` |
| `ModuleSAS` | 4 | `restock-drone-core-0625-1`, `restock-drone-core-1875-1`, `restock-drone-core-375-1`, `probeCoreOcto2.v2` |
| `ModuleScienceContainer` | 21 | `restock-drone-core-0625-1`, `restock-drone-core-1875-1`, `restock-drone-core-375-1`, `restock-mk2-pod`, `restock-pod-sphere-1`, `restock-pod-sphere-2`, `restock-pod-sphere-3`, `HECS2.ProbeCore`, … |
| `ModuleScienceExperiment` | 15 | `restock-mk2-pod`, `restock-pod-sphere-1`, `restock-pod-sphere-2`, `restock-pod-sphere-3`, `Mark1Cockpit`, `Mark2Cockpit`, `cupola`, `landerCabinSmall`, … |

| Battery: kJ per unit of the stock ElectricCharge it replaces | Parts | Which |
|---:|---:|---|
| 9 | 33 | `restock-drone-core-0625-1`, `restock-drone-core-1875-1`, `restock-drone-core-375-1`, `restock-mk2-pod`, `restock-pod-sphere-1`, `restock-pod-sphere-2`, `restock-pod-sphere-3`, `HECS2.ProbeCore`, `Mark1Cockpit`, `Mark2Cockpit`, `MpoProbe`, `MtmStage`, `batteryBank`, `batteryBankLarge`, `batteryBankMini`, `batteryPack`, `cupola`, `ksp.r.largeBatteryPack`, `landerCabinSmall`, `mk1-3pod`, `mk1pod.v2`, `mk2Cockpit.Inline`, `mk2Cockpit.Standard`, `mk2DroneCore`, `mk2LanderCabin.v2`, `mk3Cockpit.Shuttle`, `probeCoreCube`, `probeCoreHex.v2`, `probeCoreOcto.v2`, `probeCoreSphere.v2`, `probeStackLarge`, `probeStackSmall`, `roverBody.v2` |
<!-- /census:port-notes -->

These are unfinished rather than mis-scaled, and stay as the old design had them:

1. **Only kerolox engines can burn a default tank.** Every LF/Ox tank defaults to RP-1 and oxygen; the methane, hydrogen and hypergolic engines burn nothing until a tank is filled for them, which no editor can do yet (§3.3).
2. **Tank contents were reconfigurable in the old editor with no limits**: any tank, any registered resource (solid propellant in a fuel tank, oxygen in a booster), presets that lived in the UI and were not finished, tiers reset by every edit (issue #20). The format now has `holds` to limit a volume, and the converter sets it on the solid boosters only; that line is not the old design's.
3. **Stock propellant left on parts.** Eight cockpits and the Mk2 docking port keep stock MonoPropellant; the MPO probe keeps its LiquidFuel and Oxidizer, the MTM stage its 3800 units of xenon, ReStock Plus's Pug its built-in LF/Ox; the two fuel cells keep their stock ElectricCharge buffer. The pods that *were* converted (Mk1, Mk1-3, and ReStock Plus's) show what was intended. Under the new architecture the client strips every stock resource, so these parts simply hold nothing: the definitions should gain tanks or the omission should be confirmed.
4. **The OKTO2 is the only part with the probe model** (`NovaProbeModule`: SAS level and the stored-command ledger). Every other core has `NovaCommandModule`, which has neither: most were left with stock's `ModuleSAS` still on the part, and three ReStock Plus drone cores have it removed with no SAS level stated. Because the built-in antenna patch matched `NovaCommandModule`, the OKTO2 alone has **no antenna**, and because its patch removes stock's ElectricCharge and adds no battery, **no battery** either.
5. **Decoupler crossfeed lists** (`ALLOWED_RESOURCE`: RP-1 and oxygen, upward) are on the three stock radial decouplers only, and name only kerolox. Staging-derived reach (D8) replaces them; they are kept as `decoupler.crossfeed` and unused.
6. **Stack separators were removed** in favour of a "full separation" toggle on every decoupler, which was editor state on the old component, not data. Nothing in a definition says a decoupler can separate both sides. ReStock Plus's two separators are defined as plain decouplers, one of them with no explosive node named.
7. **Gimbals.** Two stock boosters (Clydesdale, Thoroughbred) lose stock's gimbal with no `gimbalRange` given, by an explicit removal. The gimbal *transform* in each definition is the part's own config's name for it; ReStock renames the transforms of stock's own engines in memory (§13), so the client should read the name from the prefab rather than trust the file.
8. **Alternators were removed from every engine with nothing in their place**, as were the science modules of pods and cores (`ModuleScienceExperiment`, `ModuleScienceContainer`): consistent with the decisions of §11, listed in the second table.
9. **Engine class is a label**, not behaviour: `booster`, `sustainer`, `vacuum` (and `ionic`) only ever chose a line in the part list. There is no sea-level Isp anywhere in the old data; every engine has its vacuum Isp at every altitude.
10. **The fuel cell's thresholds were code, not data** (start below 20 % charge, stop above 80 %): the converter writes them into the two definitions, where they are now data.
11. **`testLoadRate = 1000`** is on all 29 command parts: a debug load for exercising the power system. Kept as `load.test_power_w`, unused; it may not belong in part data at all.
12. **Waterfall plumes** were configured for the Skipper and the Dawn only (and the two nuclear engines, now dropped); the rest relied on other mods' patches. Kept as `[effects]`.
13. **The Oscar-B on a ReStock Plus install** is half the tank it is in stock: ReStock Plus patches it to 18 units and 11.25 kg (`restock-oscar-b-volume-fix.cfg`) to fit its smaller model. The old design gave it stock's 40 units' worth (200 L, 25 kg) whatever is installed, and so does the definition.

Not in the old data at all, and so not in any definition: atmospheric performance, throttle limits and spool-up, alternators, engine shrouds, variants, crew behaviour beyond a seat count, life support, parachutes, heat shields, wheels, anything aerodynamic.

## 11. Decisions

Decided by the owner, 2026-12-10:

| # | Decision |
|---|---|
| 1 | **No part has an identity in Nova unless it has been explicitly designed.** A definition is checked in and hand-owned. Nothing is generated into `data/`; there is no default rule that gives an undesigned part propellants or a mass, and no fallback: a stock part with no definition is not a Nova part (not simulated, not launchable). The census generator (§9) is an analysis aid whose output stays under `target/`. |
| 2 | **Nova's old design for stock parts is kept**, not replaced by stock's numbers: SI units (kg, N, J, W, litres); realistic-ish, gamer-friendly propellants and mixture ratios (kerolox, hydrolox, methalox, hypergolics, solids, xenon, hydrazine monopropellant); stock tanks converted to volumes with default contents (§3.2), such that a stock tank and engine have roughly the delta-v in Nova that they have in stock, with leeway for round propellant fractions (§3.4 measures it). The earlier stand-in files, which carried stock's LiquidFuel and Oxidizer at a litre per unit, are gone. |
| 3 | **Definition files are checked in**, not generated at build. `data/Parts` was written once from the old patches (`just port-parts`) and is edited by hand from here on. |
| 4 | **Stateless stock modules may stay** on a taken-over prefab (the keep-list, §4.3). **Nova owns all gameplay state.** |
| 5 | **Driven systems are not "stock, driven".** For wheels and rovers the player's inputs go to the server, which models the physical response; SAS and attitude control live on the server. A stock module is not kept running under Nova's control with its PAW scrubbed. (This overrides the earlier recommendation to drive stock's control-surface, wheel and parachute modules; the classifications of §4.2 and §4.5 that lean on it need revisiting.) |
| 6 | **KSP's science system is discarded entirely.** Parts are physical instruments which over time may support a variety of experiments. What is built first is the physical model of the environment at the spacecraft (for example the temperature where it is), not experiments. |
| 7 | **Inventories and EVA construction, ISRU, asteroids, fireworks and flags will all be redone later**: deferred, and their parts hidden. **KerbNet is dropped.** |
| 8 | **Crewed pods: lay the foundation now.** A crewed pod counts as supported before life support exists. (`crew_capacity` is declared on the 14 pods that have a design; crew itself is not simulated.) |

| 9 | **Hydrogen is working as intended.** A hydrolox stage on stock-sized tanks has about 40 % less delta-v than in stock (§3.4): hydrogen stages need bigger tanks. Nothing is resized for it. |
| 10 | **The old nuclear engine is dropped entirely.** Nova will design its own nuclear thruster later, more immersive and technically founded, "not just magically throw hydrogen out the back for high-dV thrust". The LV-N and ReStock Plus's Cherenkov have no definition and are in the backlog (§1.3); the `[nuclear_engine]` table and the `ntr-lh2` mixture are gone from the format, the converter and this document. (The old patches and the old C# model remain in `configs/overrides` and `mod/Nova.Core` as history, like the rest of the old design.) |
| 11 | **Scaling errors in the old data are corrected**, through an explicit table in the converter (`CORRECTIONS`, §10.1); design choices are not touched (mixture ratios, Isp, thrust, and the hypergolic, solid and ion delta-v differences of §3.4 stand). |
| 12 | **ModuleManager is fine and will be needed**: Nova runs alongside it, since other mods (ReStock among them) load through it. What stays true is D20: Nova does not use ModuleManager for its *own* data, which is its TOML files, and Nova's design must not depend on ModuleManager patches of its own. The consequence for where the server gets facts about parts is §13.3. |

Still open:

| # | Question | Recommendation |
|---|---|---|
| 13 | **What §10.2 leaves half-done**: the unconverted stock propellant on pods and probes, the OKTO2's missing antenna and battery, default tank contents that only kerolox can burn. | Design decisions, one file each; a file edited by hand is then `# Hand-ported`. |
| 14 | **The pod and core batteries** (§10.1): one rule now, 9 kJ per stock unit. Were the old per-class sizes deliberate? | The owner's; restoring them is deleting rows of the table. |
| 15 | **The parts the old design removed** (§1.4): still removed? | Hide them in the client until jets and separators have a design. |
| 16 | **Ablator.** Server store drained by a client report, or KSP-side part state the server only saves? | Server store, client reports mass lost per frame while ablating. |
| 17 | **Parachute drag**: stock's drag cubes, or Nova's own? Decision 5 says the module is not kept driven. | Stock's drag cubes as data; deployment state and timing on the server. |
| 18 | **Career data** (`TechRequired`, `entryCost`, `cost`). Server definitions, or reported by KSP? | Reported by KSP (§13.3) until Nova has its own tech tree. |
| 19 | **ReStock Plus definitions on an install without it** produce one warning each at every start (77). | Downgrade "part not loaded" from a warning for definitions under a directory named for a mod that is not installed, or ship them apart. |

## 12. What could not be determined without running the game

- **What a part looks like with `ModulePartVariants` stripped.** 51 player parts switch model objects by variant (the Swivel's shroud, truss mount and bare variants among them). If the prefab is left with every object active, taken-over parts show all variants at once. The agent running KSP can check on the Swivel, which is in the slice.
- **Whether stock moves a physicsless part's Nova-stated mass to its parent.** 45 player parts.
- **The other designed parts in flight.** Run in the game on 2026-12-10: the slice craft with the ported numbers (`just harness-nova`, `harness-nova-fleet`, `harness-nova-failures`: every recomputed expectation held, the 29.885 s burn and the boil-off in levels and rates included), and a full stock install with all of `data/` (`just harness-nova-full`): all 146 defined stock parts are taken over, their prefabs left with the Nova module alone, no error in KSP's log or the server's, 77 warnings for ReStock Plus's definitions, and every scene including the editor opens. What has still not been done is to put any of the other 139 designed stock parts into a vessel: the server launches only its fixture crafts, and `slice` is the one craft on stock parts. Nothing has instantiated a pod, a leg, a panel, a docking port or a physicsless part with every stock module stripped.
- **ReStock in the game.** Its 77 definitions are ported from the files of a real install (§13), but that install has never been started: what ModuleManager makes of the configs in memory, the ConfigCache it writes, and every point of §13.4 are read from files and source, not observed.
- **Whether a kept stock module survives the Nova takeover in practice** (`OnStart` order, `GameEvents` subscriptions, a quickload with tree reuse). Reasoned from source in §4.3, not run.
- **Whether module-index rewriting or placeholders is the less fragile way** to keep `ModuleCargoBay`, `ModuleSurfaceFX` and the wheel submodules pointing at the right module.
- **Whether the server's "joint above the part" is the right joint for radial decouplers and for stack decouplers mounted upside down.** Read from `catalog.rs`; not exercised.
- **Part-on-part shadowing of solar panels.** Stock raycasts each frame. The server cannot; whether the client should report an exposure fraction, or shadowing is dropped, needs a look at what it costs.
- **Drag under `-nographics` on a fresh install.** This install's `PartDatabase.cfg` has all cubes; a new one would not.
- **Modules KSP adds in code** rather than in configs (for example `ModuleTripLogger` on crewed pods at load, `ModuleEvaChute` on kerbals built in code) are not in the census, which reads configs. The kerbal parts' configs do list theirs. A dump of `prefab.Modules` from a running game would close this.
- **Localised titles** come from the `en-us` dictionary as the server reads them; KSP's own text is not compared.

## 13. ReStock, ModuleManager, and where the server gets its facts

### 13.1 The modded install

ReStock and ReStock Plus were installed with CKAN (v1.36.4, `ckan.exe` under Mono, its default repository only) into a copy of the stock install, `~/games/KSP-restock`, registered as its own CKAN instance. The stock install is untouched.

| Installed by CKAN | Version | |
|---|---|---|
| ReStock | 1.5.1 | asked for |
| ReStockPlus | 1.5.1 | asked for |
| ModuleManager | 4.3.0 | pulled in as a dependency of both |

`data/Parts/Restock` is ported from that install's files (`RESTOCK_GAMEDATA=~/games/KSP-restock/GameData just port-parts`). An earlier cut of ReStock Plus's configs taken from its GitHub repository is gone; the definitions it gave were identical to the install's for every part (same dry masses, titles, modules and transform names): the only differences in `data/Parts/Restock` between the two are the corrections of §10.1 and the dropped nuclear engine.

### 13.2 What the census sees on it

Run over the modded install (`just stock-census --gamedata ~/games/KSP-restock/GameData`, without `--doc`), the census reads the files, as the server does:

| | Stock | With ReStock and ReStock Plus |
|---|---:|---:|
| `.cfg` files | 677 | 930 |
| Parts defined in files | 483 | 607 |
| … offered to the player, by the files | 461 | 568 |
| Stock parts whose own files differ | – | 0 |
| Modules with no row in the matrix | 0 | 7 (`ModuleRestock*`, `ModuleSeeThroughObject`, `FXModuleThrottleEffects`) |

- **124 new parts**, all ReStock Plus's, 77 of them with a Nova design. By category: fuel tanks 33, structural 14, coupling 13, engines 12, pods 7, payload 6, control 4, communication 3, electrical 3, utility 3, science 3, aero 3, ground 2, thermal 1, and 17 its files already hide (old models).
- **No stock file changes.** Everything ReStock does to stock's parts it does in memory, through ModuleManager: 385 `@PART` patches reaching about 400 parts. Counted from the patch files:

| What ReStock's patches do | Parts |
|---|---:|
| Replace the model (`!MODEL`, `MODEL`, `!mesh`, `rescaleFactor`) | about 300 |
| Add modules (`MODULE`: variants, ReStock's own constraint, glow and depth-mask modules) | 236 |
| Edit stock modules in place (`@MODULE`: transform, animation and node names to match the new model) | 139 |
| Delete stock modules (`!MODULE`: usually to re-add them reconfigured) | 138 |
| Replace effects and drag cubes (`EFFECTS`, `DRAG_CUBE`, legacy `fx_*`, `sound_*`) | about 60 |
| Move or add attach nodes (`node_stack_*`, `node_attach`, `NODE`) | about 40 |
| Change bulkhead profiles and attach rules | 25 |
| Change **mass** | 6: the five Making History engine plates, and the Oscar-B (with its **resources**: 18 units for stock's 40) |
| Hide a part (`TechHidden`, `category = none`) | 52 of ReStock Plus's own that duplicate Making History parts, when Making History is installed; 31 of those have a Nova definition |
| Create, delete, rename or clone a part (`PART` in a patch, `!PART`, `@name`, `+PART`) | 0 |

So for ReStock the part *names* in the files are the names in the game, and nearly all of what changes is presentation that Nova's client must not break: the module and transform names of 139 stock parts differ in memory from every file on disk.

### 13.3 Which facts the server takes from raw `PART` files, and where each should come from

The server reads raw `.cfg` files (through `ksp-cfg`) for exactly two facts today. Dry mass, resources and modules are **not** read from them: they are Nova's (D20).

| Fact | Today | On a ModuleManager install the file can be wrong because | Should come from |
|---|---|---|---|
| **That a part exists**, under which name | Before KSP connects: the `PART` nodes in the files. After `ReportInstall`: what KSP loaded (`LoadedPart.name`). | A patch can delete a part (`!PART`), clone one (`+PART`, a new name no file has), rename one (`@name`), or create one outright; `:NEEDS` makes any of these conditional on what else is installed. | **KSP's report**, as now. It is already the post-patch truth: a definition is matched to `AvailablePart.name`, so a cloned or renamed part is defined under the name it ends up with, and a deleted one is a warning. The files are only the offline answer. |
| **A part's title** | Always the files (`title`, through the localisation dictionary), even after a report. A reported part no file names is called by its name. | `@title` patches; clones titled by their patch; the player's language is not English. | **KSP's report**: add the title to `LoadedPart` (`AvailablePart.title`, already localised and patched). Files only offline. *This is the one fact that is wrong today after a report.* |
| Attach nodes, per variant | KSP's report; offline, the extracted file. | ReStock moves nodes on about 40 parts and replaces variants on many more. | KSP's report, as now. Already right. |

Facts the server does not read from `PART` files but that have the same problem, because Nova's own files state them and a patch changes them in memory:

| Fact | Where it is today | Recommendation |
|---|---|---|
| **Transform names** the client acts on (`engine.thrust_transform`, `engine.gimbal.transform`, `rcs.thruster_transform`, the solar and deploy names) | Nova's definition, written from the part's own unpatched config | **Report them**: the client reads them from the prefab's stock modules *before* it strips them, and they override the definition's. The definition's value is then the fallback for a part with no such stock module. ReStock renames these on stock engines; the old design copied them at load for the same reason. |
| **Whether a part is offered to the player** (`category`, `TechHidden`) and career data | Not used yet | When the server needs them (an editor part list, a tech tree): from the report, not the files. ReStock Plus hides 52 of its parts only in memory. |
| **Dry mass and contents** | Nova's definition | Stay Nova's: a mass patch by another mod does not reach a Nova part, by design. Where a mod changes what a stock part *is* (the Oscar-B under ReStock Plus), the definition is a design decision to make for that install (§10.2, 13). |

**The rule this comes to: for anything about a part that KSP knows, KSP's report at `ReportInstall` is the truth, because it is taken from the compiled prefabs after every patch; the raw files are the offline fallback for when no KSP is connected, exactly as extracted attach nodes are.** That confirms the expectation, with one correction to current behaviour (titles) and one extension (transform names).

Cases, by what a patch does to a part:

- **Creates or clones** (`+PART`): KSP reports it; a definition naming it applies; before a report the server does not know it exists and a definition for it is a warning that the report clears. Nothing to change.
- **Deletes** (`!PART`): KSP does not report it; its definition is a warning and is not used. Before a report the server would offer it; the report corrects that before any game starts, since no game starts without a report except in `--dev`.
- **Renames** (`@name`): a new part as far as Nova is concerned; a definition must name the name it ends up with.
- **Edits**: only the title and the transform names reach the server, as above.

**ModuleManager's ConfigCache for the offline case.** After a run, ModuleManager writes `GameData/ModuleManager.ConfigCache`: the whole patched config database as `UrlConfig` nodes in ConfigNode text, which `ksp-cfg` could parse, with a hash of the unpatched files (`ModuleManager.ConfigSHA`) by which it decides whether the cache is still valid. It would give the offline server the post-patch part list and titles. It is **not worth reading now**: the offline server is a development and test mode, the cache exists only after a game run on that install and is stale after any file change (so the server would have to reproduce ModuleManager's hash to trust it), it still holds localisation tags rather than titles, and it does not have the attach nodes that come from models, which is the other thing an offline server lacks. If offline use of a modded install becomes real (a headless server with no KSP), the better source is the same as for attach nodes: a file *extracted from KSP's report* on that install (`just extract-attach-nodes` already writes one; it would grow titles and transform names), not a second parser for another mod's cache.

**Position.** Nova runs alongside ModuleManager and expects it on any modded install. Nova never requires it, never ships a patch for it, and takes nothing of its own from it. The server reads raw files only for what it needs before KSP speaks.

### 13.4 What needs a check in the game

None of §13.3 has been run. To settle it:

1. That `ReportInstall` on the modded install lists ReStock Plus's parts under the names the definitions use, and none of the parts ModuleManager hides is missing (hidden is not unloaded).
2. That Nova's client, which strips every stock module from a taken-over prefab, coexists with ReStock's own modules (`ModuleRestockConstraints`, `ModuleRestockDepthMask`, …) and with a ReStock-swapped model: whether those are stripped too, and what the part then looks like. This is the keep-list question (§4.3) with a mod's modules in it.
3. That the transform names on the prefab are ReStock's (`B_Gimbal` and the like) and that thrust and gimbal applied through the definition's stock names would miss.
4. Whether ModuleManager writes its cache under `-batchmode -nographics`, and what a boot costs with it (it patches about 400 parts before the part loader runs).
5. Attach nodes of ReStock-patched stock parts against `fixtures/extracted/attach-nodes.toml`, which was extracted from stock: the slice craft's stack heights will differ on a ReStock install if any of its seven parts' nodes move.

Proposed changes to `docs/architecture.md` (not made here; that document is edited elsewhere):

- **D20**: replace "There is no ModuleManager" with "Nova's own data is never a ModuleManager patch and nothing of Nova's is written into `PART` configs; ModuleManager may be present, and is expected on a modded install, for other mods."
- **§3 and §5.6, the table of sources**: a part's **title** moves from "KSP's `PART` config" to "KSP's report; the `PART` config before one". Add a row for **transform names**: "KSP's report, from the prefab's stock modules before they are stripped; Nova's definition where the prefab has none".
- **§5.6**: state the rule of §13.3 once, for every fact KSP knows about a part, and that raw files are an offline fallback only.
- **`proto/nova_control.proto`, `LoadedPart`**: add `title`, and the transform names (thrust, gimbal, RCS; deploy animations when deployables exist); later `category` and `tech_hidden`.
- **§5.6 example**: the LV-909 example still shows stock's LiquidFuel and 345 s.

## Appendix A. Every part

*Needs, to work*: work items that do not exist yet and block the part. *Also, to be complete*: the rest. *Works* / *Complete*: the milestone of §6.1 by whose end that holds. *Nova design*: the part has a definition in `data/Parts/Stock` (§1.1), or the old design removed it (§1.4); blank is the backlog. *Restatable*: whether stock's own config could be restated in the simulated subset of the schema (§9; analysis only). MH: Making History. BG: Breaking Ground.

<!-- census:parts -->
| Part | Title | Category | From | Mass t | Nova design | Needs, to work | Also, to be complete | Works | Complete | Restatable |
|---|---|---|---|---:|:-:|---|---|:-:|:-:|:-:|
| `AdvancedCanard` | Advanced Canard | Aero |  | 0.08 |  | control-surface |  | S5 | S5 |  |
| `CanardController` | Standard Canard | Aero |  | 0.1 |  | control-surface |  | S5 | S5 |  |
| `CargoStorageUnit` | SEQ-24 Cargo Storage Unit | Cargo |  | 0.4 |  | inventory |  | S6 | S6 |  |
| `CircularIntake` | Circular Intake | Aero |  | 0.04 |  | jet | keep | S5 | S5 |  |
| `Clydesdale` | S2-33 "Clydesdale" Solid Fuel Booster | Engine |  | 21 | **yes** | defs srb | engine-atm engine-fx gimbal | S2 | S2 |  |
| `ConformalStorageUnit` | SEQ-3C Conformal Storage Unit | Cargo |  | 0.02 |  | inventory |  | S6 | S6 |  |
| `Decoupler.0` | TD-06 Decoupler | Coupling |  | 0.01 | **yes** |  | variants | S0 | S1 | functional |
| `Decoupler.1` | TD-12 Decoupler | Coupling |  | 0.04 | **yes** |  | variants | S0 | S1 | functional |
| `Decoupler.1p5` | TD-18 Decoupler | Coupling | MH | 0.09 |  |  | variants | S0 | S1 | functional |
| `Decoupler.2` | TD-25 Decoupler | Coupling |  | 0.16 | **yes** |  | variants | S0 | S1 | functional |
| `Decoupler.3` | TD-37 Decoupler | Coupling |  | 0.36 | **yes** |  | variants | S0 | S1 | functional |
| `Decoupler.4` | TD-50 Decoupler | Coupling | MH | 0.64 |  |  | variants | S0 | S1 | functional |
| `DeployedCentralStation` | Probodobodyne Experiment Control Station | Cargo | BG | 0.05 |  | deploy deployed-science |  | S7 | S7 |  |
| `DeployedGoExOb` | Go-ob ED Monitor | Cargo | BG | 0.04 |  | deploy deployed-science |  | S7 | S7 |  |
| `DeployedIONExp` | Ionographer PD-22 | Cargo | BG | 0.025 |  | deploy deployed-science |  | S7 | S7 |  |
| `DeployedRTG` | Mini-NUK-PD Radioisotope Thermoelectric Generator | Cargo | BG | 0.04 |  | deploy deployed-science |  | S7 | S7 |  |
| `DeployedSatDish` | Communotron Ground HG-48 | Cargo | BG | 0.035 |  | deploy deployed-science |  | S7 | S7 |  |
| `DeployedSeismicSensor` | Grand Slam Passive Seismometer | Cargo | BG | 0.035 |  | deploy deployed-science |  | S7 | S7 |  |
| `DeployedSolarPanel` | OX-Stat-PD Photovoltaic Panel | Cargo | BG | 0.015 |  | deploy deployed-science |  | S7 | S7 |  |
| `DeployedWeatherStn` | PD-3 Weather Analyzer | Cargo | BG | 0.06 |  | deploy deployed-science |  | S7 | S7 |  |
| `EnginePlate1p5` | EP-18 Engine Plate | Coupling | MH | 0.14 |  | engine-plate | jettison variants | S3 | S3 |  |
| `EnginePlate2` | EP-25 Engine Plate | Coupling | MH | 0.25 |  | engine-plate | jettison variants | S3 | S3 |  |
| `EnginePlate3` | EP-37 Engine Plate | Coupling | MH | 0.58 |  | engine-plate | jettison variants | S3 | S3 |  |
| `EnginePlate4` | EP-50 Engine Plate | Coupling | MH | 1 |  | engine-plate | jettison variants | S3 | S3 |  |
| `EnginePlate5` | EP-12 Engine Plate | Coupling | MH | 0.062 |  | engine-plate | jettison variants | S3 | S3 |  |
| `EquiTriangle0` | SP-T06 Structural Panel | Structural | MH | 0.01 |  |  | keep variants | S0 | S1 | functional |
| `EquiTriangle1` | SP-T12 Structural Panel | Structural | MH | 0.04 |  |  | keep variants | S0 | S1 | functional |
| `EquiTriangle1p5` | SP-T18 Structural Panel | Structural | MH | 0.085 |  |  | keep variants | S0 | S1 | functional |
| `EquiTriangle2` | SP-T25 Structural Panel | Structural | MH | 0.15 |  |  | keep variants | S0 | S1 | functional |
| `FanShroud.01` | S-062 Fan Shroud | Aero | BG | 0.04 |  |  | variants | S0 | S1 | functional |
| `FanShroud.02` | S-12 Fan Shroud | Aero | BG | 0.13 |  |  | variants | S0 | S1 | functional |
| `FanShroud.03` | S-25 Fan Shroud | Aero | BG | 0.42 |  |  | variants | S0 | S1 | functional |
| `FuelCell` | Fuel Cell | Electrical |  | 0.05 | **yes** |  |  | S0 | S0 | complete |
| `FuelCellArray` | Fuel Cell Array | Electrical |  | 0.24 | **yes** |  |  | S0 | S0 | complete |
| `GearFixed` | LY-01 Fixed Landing Gear | Ground |  | 0.022 |  | wheels |  | S5 | S5 |  |
| `GearFree` | LY-05 Steerable Landing Gear | Ground |  | 0.015 |  | wheels |  | S5 | S5 |  |
| `GearLarge` | LY-99 Extra Large Landing Gear | Ground |  | 0.6 |  | light wheels | keep parachute | S5 | S5 |  |
| `GearMedium` | LY-60 Large Landing Gear | Ground |  | 0.4 |  | light wheels | keep parachute | S5 | S5 |  |
| `GearSmall` | LY-35 Medium Landing Gear | Ground |  | 0.25 |  | light wheels | keep parachute | S5 | S5 |  |
| `GooExperiment` | Mystery Goo™ Containment Unit\u0020 | Science |  | 0.05 | **yes** | deploy science |  | S4 | S4 |  |
| `GrapplingDevice` | Advanced Grabbing Unit | Coupling |  | 0.075 |  | deploy grapple | keep variants | S6 | S6 |  |
| `HECS2.ProbeCore` | Probodobodyne HECS2 | Pods |  | 0.2 | **yes** |  | command-full comms reaction-wheel sas science | S0 | S4 | functional |
| `HeatShield0` | Heat Shield (0.625m) | Thermal |  | 0.025 |  | ablator decoupler-omni | keep | S2 | S2 |  |
| `HeatShield1` | Heat Shield (1.25m) | Thermal |  | 0.1 |  | ablator decoupler-omni | jettison keep | S2 | S2 |  |
| `HeatShield1p5` | Heat Shield (1.875m) | Thermal | MH | 0.3 |  | ablator decoupler-omni | jettison keep | S2 | S2 |  |
| `HeatShield2` | Heat Shield (2.5m) | Thermal |  | 0.5 |  | ablator decoupler-omni | jettison keep | S2 | S2 |  |
| `HeatShield3` | Heat Shield (3.75m) | Thermal |  | 1 |  | ablator decoupler-omni | jettison keep | S2 | S2 |  |
| `HighGainAntenna` | Communotron HG-55 | Communication |  | 0.075 | **yes** | comms deploy |  | S4 | S4 |  |
| `HighGainAntenna5` | HG-5 High Gain Antenna | (not offered) |  | 0.07 | **yes** | comms deploy |  | S4 | S4 |  |
| `HighGainAntenna5.v2` | HG-5 High Gain Antenna | Communication |  | 0.07 | **yes** | comms deploy |  | S4 | S4 |  |
| `ISRU` | Convert-O-Tron 250 | Utility |  | 4.25 |  | deploy isru thermal |  | S7 | S7 |  |
| `InflatableAirlock` | Inflatable Airlock | Coupling | MH | 0.1 |  | deploy docking science |  | S6 | S6 |  |
| `InflatableHeatShield` | Heat Shield (10m) | Thermal |  | 1.5 |  | decoupler-omni deploy | jettison | S3 | S3 |  |
| `InfraredTelescope` | SENTINEL Infrared Telescope | Science |  | 0.1 |  | asteroids science | keep | S7 | S7 |  |
| `IntakeRadialLong` | Adjustable Ramp Intake (Radial) | Aero |  | 0.01 |  | jet |  | S5 | S5 |  |
| `JetEngine` | J-33 "Wheesley" Turbofan Engine | Engine |  | 1.5 | removed | jet | alternator deploy engine-atm engine-fx keep | S5 | S5 |  |
| `Large.Crewed.Lab` | Mobile Processing Lab MPL-LG-2 | Science |  | 3.5 |  | crew inventory science | comms keep life-support | S6 | S6 |  |
| `LargeTank` | Large Holding Tank | FuelTank |  | 2 |  | defs | resource-ops | S1 | S2 |  |
| `LaunchEscapeSystem` | Launch Escape System | Utility |  | 0.9 |  | defs srb | engine-atm engine-fx | S2 | S2 |  |
| `LgRadialSolarPanel` | OX-STAT-XL Photovoltaic Panels | Electrical |  | 0.04 |  |  |  | S0 | S0 | complete |
| `LiquidEngineKE-1` | Kerbodyne KE-1 "Mastodon" Liquid Fuel Engine | Engine | MH | 5 |  |  | alternator engine-atm engine-fx gimbal jettison keep variants | S0 | S2 | functional |
| `LiquidEngineLV-T91` | LV-T91 "Cheetah" Liquid Fuel Engine | Engine | MH | 1 |  |  | alternator engine-atm engine-fx gimbal jettison variants | S0 | S2 | functional |
| `LiquidEngineLV-TX87` | LV-TX87 "Bobcat" Liquid Fuel Engine | Engine | MH | 2 |  |  | alternator engine-atm engine-fx gimbal jettison variants | S0 | S2 | functional |
| `LiquidEngineRE-I2` | RE-I2 "Skiff" Liquid Fuel Engine | Engine | MH | 1.6 |  |  | alternator engine-atm engine-fx gimbal jettison keep variants | S0 | S2 | functional |
| `LiquidEngineRE-J10` | RE-J10 "Wolfhound" Liquid Fuel Engine | Engine | MH | 3.3 |  |  | alternator engine-atm engine-fx gimbal jettison variants | S0 | S2 | functional |
| `LiquidEngineRK-7` | RK-7 "Kodiak" Liquid Fueled Engine | Engine | MH | 1.25 |  |  | alternator engine-atm engine-fx jettison variants | S0 | S2 | functional |
| `LiquidEngineRV-1` | RV-1 "Cub" Vernier Engine | Engine | MH | 0.18 |  |  | engine-atm engine-fx gimbal | S0 | S2 | functional |
| `MEMLander` | Munar Excursion Module (M.E.M.) | Pods | MH | 1.355 |  | crew defs | command-full comms fairing inventory keep life-support rcs science | S3 | S6 |  |
| `MK1CrewCabin` | Mk1 Crew Cabin | Utility |  | 1 |  | comms crew inventory science | keep life-support | S6 | S6 |  |
| `MK1Fuselage` | Mk1 Liquid Fuel Fuselage | FuelTank |  | 0.25 |  |  |  | S0 | S0 | complete |
| `MK1IntakeFuselage` | Mk1 Diverterless Supersonic Intake | Aero |  | 0.17 |  | jet | keep | S5 | S5 |  |
| `Magnetometer` | Magnetometer Boom | Science |  | 0.05 |  | deploy science |  | S4 | S4 |  |
| `Mark1Cockpit` | Mk1 Cockpit | Pods |  | 1.25 | **yes** | crew defs | command-full comms inventory keep life-support reaction-wheel science | S3 | S6 |  |
| `Mark2Cockpit` | Mk1 Inline Cockpit | Pods |  | 1 | **yes** | crew defs | command-full comms inventory keep life-support reaction-wheel science | S3 | S6 |  |
| `MassiveBooster` | S1 SRB-KD25k "Kickback" Solid Fuel Booster | Engine |  | 4.5 | **yes** | defs srb | engine-atm engine-fx variants | S2 | S2 |  |
| `MiniDrill` | 'Drill-O-Matic Junior' Mining Excavator | Utility |  | 0.25 |  | deploy isru thermal |  | S7 | S7 |  |
| `MiniISRU` | Convert-O-Tron 125 | Utility |  | 1.25 |  | isru thermal |  | S7 | S7 |  |
| `Mite` | FM1 "Mite" Solid Fuel Booster | Engine |  | 0.075 | **yes** | defs srb | engine-atm engine-fx jettison | S2 | S2 |  |
| `Mk1FuselageStructural` | Structural Fuselage | Structural |  | 0.1 |  |  |  | S0 | S0 | complete |
| `Mk2Pod` | Mk2 Command Pod | Pods | MH | 1.56 |  | crew | command-full comms inventory keep life-support reaction-wheel science | S3 | S6 |  |
| `MpoProbe` | MPO Probe | Pods |  | 0.395 | **yes** |  | command-full comms reaction-wheel sas science | S0 | S4 | functional |
| `MtmStage` | MTM Stage | Pods |  | 0.415 | **yes** | defs | command-full comms reaction-wheel sas | S1 | S4 | functional |
| `OrbitalScanner` | M4435 Narrow-Band Scanner | Science |  | 0.1 |  | deploy isru | comms | S7 | S7 |  |
| `Panel0` | SP-S06 Structural Panel | Structural | MH | 0.02 |  |  | variants | S0 | S1 | functional |
| `Panel1` | SP-S12 Structural Panel | Structural | MH | 0.075 |  |  | variants | S0 | S1 | functional |
| `Panel1p5` | SP-S18 Structural Panel | Structural | MH | 0.17 |  |  | variants | S0 | S1 | functional |
| `Panel2` | SP-S25 Structural Panel | Structural | MH | 0.3 |  |  | variants | S0 | S1 | functional |
| `Pollux` | THK "Pollux" Solid Fuel Booster | Engine | MH | 8 |  | defs srb | engine-atm engine-fx | S2 | S2 |  |
| `PotatoComet` | A potato like comet | (not offered) |  | 150 |  | asteroids |  | S7 | S7 |  |
| `PotatoRoid` | A potato like rock | (not offered) |  | 150 |  | asteroids |  | S7 | S7 |  |
| `R8winglet` | AV-R8 Winglet | Aero |  | 0.1 |  | control-surface |  | S5 | S5 |  |
| `RAPIER` | CR-7 R.A.P.I.E.R. Engine | Engine |  | 2 | removed | jet multimode | engine-atm engine-fx gimbal | S5 | S5 |  |
| `RCSBlock.v2` | RV-105 RCS Thruster Block | Control |  | 0.04 | **yes** | rcs | variants | S2 | S2 |  |
| `RCSFuelTank` | FL-R120 RCS Fuel Tank | FuelTank |  | 0.08 | **yes** | defs |  | S1 | S1 | complete |
| `RCSLinearSmall` | Place Anywhere 1 Linear RCS Port | Control |  | 0.00125 | **yes** | rcs | variants | S2 | S2 |  |
| `RCSTank1-2` | FL-R750 RCS Fuel Tank | FuelTank |  | 0.4 | **yes** | defs | variants | S1 | S1 | functional |
| `RCSblock.01.small` | RV-1X Variable Thruster Block | Control |  | 0.005 | **yes** | rcs | variants | S2 | S2 |  |
| `RadialDrill` | 'Drill-O-Matic' Mining Excavator | Utility |  | 1.25 |  | deploy isru thermal |  | S7 | S7 |  |
| `RadialOreTank` | Radial Holding Tank | FuelTank |  | 0.125 |  | defs | resource-ops | S1 | S2 |  |
| `RelayAntenna100` | RA-100 Relay Antenna | Communication |  | 0.65 | **yes** | comms |  | S4 | S4 |  |
| `RelayAntenna5` | RA-2 Relay Antenna | Communication |  | 0.15 | **yes** | comms |  | S4 | S4 |  |
| `RelayAntenna50` | RA-15 Relay Antenna | Communication |  | 0.3 | **yes** | comms |  | S4 | S4 |  |
| `ReleaseValve` | FTE-1 Drain Valve | FuelTank |  | 0.01 |  | resource-ops |  | S2 | S2 |  |
| `RobotArmScanner.S1` | CRSY Light Scanning Arm | Science | BG | 0.06 |  | science |  | S4 | S4 |  |
| `RobotArmScanner.S2` | SPRT Medium Scanning Arm | Science | BG | 0.14 |  | science |  | S4 | S4 |  |
| `RobotArmScanner.S3` | OP-E Large Scanning Arm | Science | BG | 0.3 |  | science |  | S4 | S4 |  |
| `Rockomax16.BW` | Rockomax X200-16 Fuel Tank | FuelTank |  | 1 | **yes** |  | variants | S0 | S1 | functional |
| `Rockomax32.BW` | Rockomax X200-32 Fuel Tank | FuelTank |  | 2 | **yes** |  | variants | S0 | S1 | functional |
| `Rockomax64.BW` | Rockomax Jumbo-64 Fuel Tank | FuelTank |  | 4 | **yes** |  | variants | S0 | S1 | functional |
| `Rockomax8BW` | Rockomax X200-8 Fuel Tank | FuelTank |  | 0.5 | **yes** |  | variants | S0 | S1 | functional |
| `RotorEngine.02` | R121 Turboshaft Engine | Robotics | BG | 0.6 |  | engine-plate jet robotics | alternator | S7 | S7 |  |
| `RotorEngine.03` | R7000 Turboshaft Engine | Robotics | BG | 1.2 |  | engine-plate jet robotics | alternator | S7 | S7 |  |
| `SSME` | S3 KS-25 "Vector" Liquid Fuel Engine | Engine |  | 4 | **yes** |  | alternator engine-atm engine-fx gimbal jettison | S0 | S2 | functional |
| `ScienceBox` | Experiment Storage Unit | Science |  | 0.05 |  | science | keep | S4 | S4 |  |
| `Separator.0` | TS-06 Stack Separator | Coupling |  | 0.01 | removed | decoupler-omni | variants | S1 | S1 |  |
| `Separator.1` | TS-12 Stack Separator | Coupling |  | 0.05 | removed | decoupler-omni | variants | S1 | S1 |  |
| `Separator.1p5` | TS-18 Stack Separator | Coupling | MH | 0.12 |  | decoupler-omni | variants | S1 | S1 |  |
| `Separator.2` | TS-25 Stack Separator | Coupling |  | 0.21 | removed | decoupler-omni | variants | S1 | S1 |  |
| `Separator.3` | TS-37 Stack Separator | Coupling |  | 0.48 | removed | decoupler-omni | variants | S1 | S1 |  |
| `Separator.4` | TS-50 Stack Separator | Coupling | MH | 0.85 |  | decoupler-omni | variants | S1 | S1 |  |
| `ServiceBay.125.v2` | Service Bay (1.25m) | Payload |  | 0.1 |  | cargo-bay deploy | keep | S3 | S3 |  |
| `ServiceBay.250.v2` | Service Bay (2.5m) | Payload |  | 0.3 |  | cargo-bay deploy | keep | S3 | S3 |  |
| `ServiceModule18` | SM-18 Service Module | Payload | MH | 0.15 |  | cargo-bay jettison |  | S3 | S3 |  |
| `ServiceModule25` | SM-25 Service Module | Payload | MH | 0.5 |  | cargo-bay comms jettison |  | S4 | S4 |  |
| `Shrimp` | F3S0 "Shrimp" Solid Fuel Booster | Engine |  | 0.15 | **yes** | defs srb | engine-atm engine-fx jettison | S2 | S2 |  |
| `Size.1.5.Cone` | Protective Rocket Nosecone Mk5A | Aero | MH | 0.12 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Monoprop` | FL-R400 RCS Fuel Tank | FuelTank | MH | 0.25 |  | defs | variants | S1 | S1 | functional |
| `Size1p5.Size0.Adapter.01` | FL-A150 Fuel Tank Adapter | FuelTank | MH | 0.1 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Size1.Adapter.01` | FL-A151L Fuel Tank Adapter | FuelTank | MH | 0.375 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Size1.Adapter.02` | FL-A151S Fuel Tank Adapter | FuelTank | MH | 0.1 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Size2.Adapter.01` | FL-A215 Fuel Tank Adapter | FuelTank | MH | 0.75 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Strut.Decoupler` | Size 1.5 Decoupler | Coupling | MH | 0.09 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Tank.01` | FL-TX220 Fuel Tank | FuelTank | MH | 0.1375 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Tank.02` | FL-TX440 Fuel Tank | FuelTank | MH | 0.275 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Tank.03` | FL-TX900 Fuel Tank | FuelTank | MH | 0.5625 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Tank.04` | FL-TX1800 Fuel Tank | FuelTank | MH | 1.125 |  |  | variants | S0 | S1 | functional |
| `Size1p5.Tank.05` | FL-C1000 Fuel Tank | FuelTank | MH | 0.75 |  | defs srb | engine-atm engine-fx variants | S2 | S2 |  |
| `Size1to0ServiceModule` | SM-6A Service Module | Payload | MH | 0.075 |  | cargo-bay jettison |  | S3 | S3 |  |
| `Size2LFB` | LFB KR-1x2 "Twin-Boar" Liquid Fuel Engine | (not offered) |  | 10.5 | **yes** |  | engine-atm engine-fx gimbal keep | S0 | S2 |  |
| `Size2LFB.v2` | LFB KR-1x2 "Twin-Boar" Liquid Fuel Engine | Engine |  | 10.5 | **yes** |  | engine-atm engine-fx gimbal keep | S0 | S2 | functional |
| `Size3.Size4.Adapter.01` | Kerbodyne S3-S4 Adapter Tank | FuelTank | MH | 4 |  |  |  | S0 | S0 | complete |
| `Size3AdvancedEngine` | Kerbodyne KR-2L+ "Rhino" Liquid Fuel Engine | Engine |  | 9 | **yes** |  | alternator engine-atm engine-fx gimbal jettison keep | S0 | S2 | functional |
| `Size3EngineCluster` | S3 KS-25x4 "Mammoth" Liquid Fuel Engine | Engine |  | 15 | **yes** |  | alternator engine-atm engine-fx gimbal | S0 | S2 | functional |
| `Size3LargeTank` | Kerbodyne S3-14400 Tank | Propulsion |  | 9 | **yes** |  | variants | S0 | S1 | functional |
| `Size3MediumTank` | Kerbodyne S3-7200 Tank | Propulsion |  | 4.5 | **yes** |  | variants | S0 | S1 | functional |
| `Size3SmallTank` | Kerbodyne S3-3600 Tank | Propulsion |  | 2.25 | **yes** |  | variants | S0 | S1 | functional |
| `Size3To2Adapter.v2` | Kerbodyne ADTP-2-3 | FuelTank |  | 1.875 |  |  | variants | S0 | S1 | functional |
| `Size4.EngineAdapter.01` | Kerbodyne Engine Cluster Adapter Tank | FuelTank | MH | 5.625 |  |  |  | S0 | S0 | complete |
| `Size4.Tank.01` | Kerbodyne S4-64 Fuel Tank | FuelTank | MH | 4 |  |  |  | S0 | S0 | complete |
| `Size4.Tank.02` | Kerbodyne S4-128 Fuel Tank | FuelTank | MH | 8 |  |  |  | S0 | S0 | complete |
| `Size4.Tank.03` | Kerbodyne S4-256 Fuel Tank | FuelTank | MH | 16 |  |  |  | S0 | S0 | complete |
| `Size4.Tank.04` | Kerbodyne S4-512 Fuel Tank | FuelTank | MH | 32 |  |  |  | S0 | S0 | complete |
| `SmallGearBay` | LY-10 Small Landing Gear | Ground |  | 0.045 |  | light wheels | keep parachute | S5 | S5 |  |
| `SmallTank` | Small Holding Tank | FuelTank |  | 0.5 |  | defs | resource-ops | S1 | S2 |  |
| `StandardCtrlSrf` | Elevon 1 | Aero |  | 0.05 |  | control-surface |  | S5 | S5 |  |
| `SurfAntenna` | Communotron 16-S | Communication |  | 0.015 | **yes** | comms |  | S4 | S4 |  |
| `SurfaceScanner` | Surface Scanning Module | Science |  | 0.005 |  | isru |  | S7 | S7 |  |
| `SurveyScanner` | M700 Survey Scanner | Science |  | 0.2 |  | deploy isru |  | S7 | S7 |  |
| `Thoroughbred` | S2-17 "Thoroughbred" Solid Fuel Booster | Engine |  | 10 | **yes** | defs srb | engine-atm engine-fx gimbal keep | S2 | S2 |  |
| `Triangle0` | SP-R06 Structural Panel | Structural | MH | 0.01 |  |  | keep variants | S0 | S1 | functional |
| `Triangle1` | SP-R12 Structural Panel | Structural | MH | 0.04 |  |  | keep variants | S0 | S1 | functional |
| `Triangle1p5` | SP-R18 Structural Panel | Structural | MH | 0.085 |  |  | keep variants | S0 | S1 | functional |
| `Triangle2` | SP-R25 Structural Panel | Structural | MH | 0.15 |  |  | keep variants | S0 | S1 | functional |
| `Tube1` | T-12 Structural Tube | Structural | MH | 0.075 |  |  | variants | S0 | S1 | functional |
| `Tube1p5` | T-18 Structural Tube | Structural | MH | 0.075 |  |  | variants | S0 | S1 | functional |
| `Tube2` | T-25 Structural Tube | Structural | MH | 0.075 |  |  | variants | S0 | S1 | functional |
| `Tube3` | T-37 Structural Tube | Structural | MH | 0.075 |  |  | variants | S0 | S1 | functional |
| `Tube4` | T-50 Structural Tube | Structural | MH | 0.075 |  |  | variants | S0 | S1 | functional |
| `adapterEngines` | Mk3 Engine Mount | Structural |  | 0.7 |  |  |  | S0 | S0 | complete |
| `adapterLargeSmallBi` | TVR-200L Stack Bi-Adapter | Structural |  | 0.1 |  |  | variants | S0 | S1 | functional |
| `adapterLargeSmallQuad` | TVR-400L Stack Quad-Adapter | Structural |  | 0.2 |  |  | variants | S0 | S1 | functional |
| `adapterLargeSmallTri` | TVR-300L Stack Tri-Adapter | Structural |  | 0.15 |  |  | variants | S0 | S1 | functional |
| `adapterMk3-Mk2` | Mk3 to Mk2 Adapter | FuelTank |  | 1.43 | **yes** |  |  | S0 | S0 | complete |
| `adapterMk3-Size2` | Mk3 to 2.5m Adapter | FuelTank |  | 1.79 | **yes** |  |  | S0 | S0 | complete |
| `adapterMk3-Size2Slant` | Mk3 to 2.5m Adapter Slanted | FuelTank |  | 1.79 | **yes** |  |  | S0 | S0 | complete |
| `adapterSize2-Mk2` | 2.5m to Mk2 Adapter | FuelTank |  | 0.57 | **yes** |  |  | S0 | S0 | complete |
| `adapterSize2-Size1` | C7 Brand Adapter - 2.5m to 1.25m | FuelTank |  | 0.57 | **yes** |  |  | S0 | S0 | complete |
| `adapterSize2-Size1Slant` | C7 Brand Adapter Slanted - 2.5m to 1.25m | FuelTank |  | 0.57 | **yes** |  |  | S0 | S0 | complete |
| `adapterSize3-Mk3` | Mk3 to 3.75m Adapter | FuelTank |  | 1.79 | **yes** |  |  | S0 | S0 | complete |
| `adapterSmallMiniShort` | FL-A5 Adapter | Structural |  | 0.04 |  |  | variants | S0 | S1 | functional |
| `adapterSmallMiniTall` | FL-A10 Adapter | Structural |  | 0.05 |  |  | variants | S0 | S1 | functional |
| `advSasModule` | Advanced Inline Stabilizer | Control |  | 0.1 | **yes** | reaction-wheel |  | S2 | S2 |  |
| `airScoop` | XM-G50 Radial Air Intake | Aero |  | 0.02 |  | jet |  | S5 | S5 |  |
| `airbrake1` | A.I.R.B.R.A.K.E.S | Aero |  | 0.05 |  | control-surface | keep | S5 | S5 |  |
| `airlinerCtrlSrf` | FAT-455 Aeroplane Control Surface | Aero |  | 0.17 |  | control-surface |  | S5 | S5 |  |
| `airlinerMainWing` | FAT-455 Aeroplane Main Wing | Aero |  | 0.78 |  | keep |  | S1 | S1 |  |
| `airlinerTailFin` | FAT-455 Aeroplane Tail Fin | Aero |  | 0.36 |  | control-surface | keep | S5 | S5 |  |
| `airplaneTail` | Tail Connector A | Aero |  | 0.2 |  |  | keep | S0 | S1 | functional |
| `airplaneTailB` | Tail Connector B | Aero |  | 0.2 |  |  | keep | S0 | S1 | functional |
| `asasmodule1-2` | Advanced Reaction Wheel Module, Large | Control |  | 0.2 | **yes** | reaction-wheel |  | S2 | S2 |  |
| `avionicsNoseCone` | CH-J3 Fly-By-Wire Avionics Hub | Control |  | 0.08 |  | sas | comms keep | S2 | S4 |  |
| `basicFin` | Basic Fin | Aero |  | 0.01 |  | keep |  | S1 | S1 |  |
| `batteryBank` | Z-1k Rechargeable Battery Bank | Electrical |  | 0.05 | **yes** |  |  | S0 | S0 | complete |
| `batteryBankLarge` | Z-4K Rechargeable Battery Bank | Electrical |  | 0.2 | **yes** |  |  | S0 | S0 | complete |
| `batteryBankMini` | Z-200 Rechargeable Battery Bank | Electrical |  | 0.01 | **yes** |  |  | S0 | S0 | complete |
| `batteryPack` | Z-100 Rechargeable Battery Pack | Electrical |  | 0.005 | **yes** |  |  | S0 | S0 | complete |
| `cargoContainer` | SEQ-9 Container Module | Cargo |  | 0.15 |  | inventory |  | S6 | S6 |  |
| `commDish` | Communotron 88-88 | Communication |  | 0.1 | **yes** | comms deploy |  | S4 | S4 |  |
| `controller1000` | KAL-1000 Controller | Robotics | BG | 0.01 |  | robotics |  | S7 | S7 |  |
| `crewCabin` | PPD-10 Hitchhiker Storage Container | Utility |  | 2.25 |  | crew inventory science | keep life-support | S6 | S6 |  |
| `cupola` | PPD-12 Cupola Module | Pods |  | 0.94 | **yes** | crew defs | command-full comms keep life-support reaction-wheel science | S3 | S6 |  |
| `delta.small` | Small Delta Wing | Aero |  | 0.05 |  | keep |  | S1 | S1 |  |
| `deltaWing` | Delta Wing | Aero |  | 0.2 |  | keep |  | S1 | S1 |  |
| `dockingPort1` | Clamp-O-Tron Shielded Docking Port | Coupling |  | 0.1 | **yes** | deploy docking | keep | S6 | S6 |  |
| `dockingPort2` | Clamp-O-Tron Docking Port | Coupling |  | 0.05 | **yes** | docking | keep | S6 | S6 |  |
| `dockingPort3` | Clamp-O-Tron Docking Port Jr. | Coupling |  | 0.02 | **yes** | docking |  | S6 | S6 |  |
| `dockingPortLarge` | Clamp-O-Tron Docking Port Sr. | Coupling |  | 0.2 | **yes** | docking | keep variants | S6 | S6 |  |
| `dockingPortLateral` | Inline Clamp-O-Tron | Coupling |  | 0.3 | **yes** | deploy docking | keep | S6 | S6 |  |
| `domeLight1` | Domelight Mk1 | Utility |  | 0.002 |  | light | variants | S4 | S4 |  |
| `elevon2` | Elevon 2 | Aero |  | 0.06 |  | control-surface |  | S5 | S5 |  |
| `elevon3` | Elevon 3 | Aero |  | 0.08 |  | control-surface |  | S5 | S5 |  |
| `elevon5` | Elevon 5 | Aero |  | 0.08 |  | control-surface |  | S5 | S5 |  |
| `engineLargeSkipper.v2` | RE-I5 "Skipper" Liquid Fuel Engine | Engine |  | 3 | **yes** |  | alternator engine-atm engine-fx gimbal jettison variants | S0 | S2 | functional |
| `evaChute` | Personal Parachute | Cargo |  | 0.004 |  | inventory |  | S6 | S6 |  |
| `evaCylinder` | EVA Fuel Cylinders | Cargo |  | 0.005 |  | eva inventory |  | S6 | S6 |  |
| `evaJetpack` | EVA Jetpack | Cargo |  | 0.02 |  | eva inventory |  | S6 | S6 |  |
| `evaRepairKit` | EVA Repair Kit | Cargo |  | 0.005 |  | inventory |  | S6 | S6 |  |
| `evaScienceKit` | EVA Experiments Kit | Cargo |  | 0.015 |  | inventory |  | S6 | S6 |  |
| `externalTankCapsule` | R-11 'Baguette' External Tank | Propulsion |  | 0.03375 | **yes** |  | variants | S0 | S1 | functional |
| `externalTankRound` | R-4 'Dumpling' External Tank | Propulsion |  | 0.01375 | **yes** |  | variants | S0 | S1 | functional |
| `externalTankToroid` | R-12 'Doughnut' External Tank | FuelTank |  | 0.0375 | **yes** |  | variants | S0 | S1 | functional |
| `fairingSize1` | AE-FF1 Airstream Protective Shell (1.25m) | Payload |  | 0.075 |  | cargo-bay fairing | variants | S3 | S3 |  |
| `fairingSize1p5` | AE-FF1.5 Airstream Protective Shell (1.875m) | Payload | MH | 0.15 |  | cargo-bay fairing | variants | S3 | S3 |  |
| `fairingSize2` | AE-FF2 Airstream Protective Shell (2.5m) | Payload |  | 0.175 |  | cargo-bay fairing | variants | S3 | S3 |  |
| `fairingSize3` | AE-FF3 Airstream Protective Shell (3.75m) | Payload |  | 0.475 |  | cargo-bay fairing | variants | S3 | S3 |  |
| `fairingSize4` | AE-FF5 Airstream Protective Shell (5m) | Payload | MH | 0.8 |  | cargo-bay fairing | variants | S3 | S3 |  |
| `fireworksLauncherBig` | Starshot-32 | Utility |  | 0.03 |  | firework |  | S7 | S7 |  |
| `fireworksLauncherSmall` | Starshot-8 | Utility |  | 0.00125 |  | firework |  | S7 | S7 |  |
| `flag` | flag | (not offered) |  | – |  | eva | keep | S3 | S3 |  |
| `flagPartFlat` | RFP-F Flag Flat | Utility |  | 0.00015 |  | keep | variants | S1 | S1 |  |
| `flagPartSize0` | RFP-0 Flag (.625m) | Utility |  | 0.000025 |  | keep | variants | S1 | S1 |  |
| `flagPartSize1` | RFP-1 Flag (1.25m) | Utility |  | 0.00005 |  | keep | variants | S1 | S1 |  |
| `flagPartSize1p5` | RFP-1.5 Flag (1.875m) | Utility | MH | 0.000125 |  | keep | variants | S1 | S1 |  |
| `flagPartSize2` | RFP-2 Flag (2.5m) | Utility |  | 0.000225 |  | keep | variants | S1 | S1 |  |
| `flagPartSize3` | RFP-3 Flag (3.75m) | Utility |  | 0.0005 |  | keep | variants | S1 | S1 |  |
| `flagPartSize4` | RFP-4 Flag (5m) | Utility | MH | 0.0009 |  | keep | variants | S1 | S1 |  |
| `foldingRadLarge` | Thermal Control System (large) | Thermal |  | 1 | **yes** | deploy thermal |  | S4 | S4 |  |
| `foldingRadMed` | Thermal Control System (medium) | Thermal |  | 0.25 | **yes** | deploy thermal |  | S4 | S4 |  |
| `foldingRadSmall` | Thermal Control System (small) | Thermal |  | 0.05 | **yes** | deploy thermal |  | S4 | S4 |  |
| `fuelLine` | FTX-2 External Fuel Duct | FuelTank |  | 0.05 |  | retired | strut variants | never | never |  |
| `fuelTank` | FL-T400 Fuel Tank | FuelTank |  | 0.25 | **yes** |  | variants | S0 | S1 | functional |
| `fuelTank.long` | FL-T800 Fuel Tank | FuelTank |  | 0.5 | **yes** |  | variants | S0 | S1 | functional |
| `fuelTankSmall` | FL-T200 Fuel Tank | FuelTank |  | 0.125 | **yes** |  | variants | S0 | S1 | functional |
| `fuelTankSmallFlat` | FL-T100 Fuel Tank | FuelTank |  | 0.0625 | **yes** |  | variants | S0 | S1 | functional |
| `groundAnchor` | Stamp-O-Tron Ground Anchor | Cargo |  | 0.05 |  | deploy inventory |  | S6 | S6 |  |
| `groundLight1` | Work Lamp (Small) | Cargo |  | 0.002 |  | inventory light |  | S6 | S6 |  |
| `groundLight2` | Work Lamp (Stand) | Cargo |  | 0.003 |  | inventory light |  | S6 | S6 |  |
| `hinge.01` | G-11 Hinge | Robotics | BG | 0.08 |  | robotics | variants | S7 | S7 |  |
| `hinge.01.s` | G-00 Hinge | Robotics | BG | 0.01 |  | robotics | variants | S7 | S7 |  |
| `hinge.03` | G-12L Alligator Hinge | Robotics | BG | 0.1 |  | robotics | keep variants | S7 | S7 |  |
| `hinge.03.s` | G-01L Alligator Hinge | Robotics | BG | 0.08 |  | robotics | keep variants | S7 | S7 |  |
| `hinge.04` | G-32W Hinge | Robotics | BG | 0.4 |  | robotics | keep variants | S7 | S7 |  |
| `ionEngine` | IX-6315 "Dawn" Electric Propulsion System | Engine |  | 0.25 | **yes** | defs ion | engine-atm engine-fx | S4 | S4 |  |
| `kerbalEVA` | kerbalEVA | (not offered) |  | – |  | eva inventory science | keep | S6 | S6 |  |
| `kerbalEVAFuture` | kerbalEVAFuture | (not offered) | BG | – |  | eva inventory science | keep | S6 | S6 |  |
| `kerbalEVASlimSuit` | kerbalEVASlimSuit | (not offered) |  | – |  | eva inventory science | keep | S6 | S6 |  |
| `kerbalEVASlimSuitFemale` | kerbalEVASlimSuitFemale | (not offered) |  | – |  | eva inventory science | keep | S6 | S6 |  |
| `kerbalEVAVintage` | kerbalEVAVintage | (not offered) | MH | – |  | eva inventory science | keep | S6 | S6 |  |
| `kerbalEVAfemale` | kerbalEVAfemale | (not offered) |  | – |  | eva inventory science | keep | S6 | S6 |  |
| `kerbalEVAfemaleFuture` | kerbalEVAfemaleFuture | (not offered) | BG | – |  | eva inventory science | keep | S6 | S6 |  |
| `kerbalEVAfemaleVintage` | kerbalEVAfemaleVintage | (not offered) | MH | – |  | eva inventory science | keep | S6 | S6 |  |
| `ksp.r.largeBatteryPack` | Z-400 Rechargeable Battery | Electrical |  | 0.02 | **yes** |  |  | S0 | S0 | complete |
| `kv1Pod` | KV-1 'Onion' Reentry Module | Pods | MH | 0.75 |  | ablator crew decoupler-radial | command-full comms inventory keep life-support science | S3 | S6 |  |
| `kv2Pod` | KV-2 ‘Pea’ Reentry Module | Pods | MH | 1.5 |  | ablator crew decoupler-radial | command-full comms inventory keep life-support science | S3 | S6 |  |
| `kv3Pod` | KV-3 'Pomegranate' Reentry Module | Pods | MH | 2.25 |  | ablator crew decoupler-radial | command-full comms inventory keep life-support science | S3 | S6 |  |
| `lGripPad` | GP-156 Grip Pad | Structural | BG | 0.078 |  | keep | variants | S1 | S1 |  |
| `lGripStrip` | GPS-156 Grip Strip | Structural | BG | 0.078 |  | keep |  | S1 | S1 |  |
| `ladder1` | Pegasus I Mobility Enhancer | Utility |  | 0.005 |  |  |  | S0 | S0 | complete |
| `landerCabinSmall` | Mk1 Lander Can | Pods |  | 0.6 | **yes** | crew defs | command-full comms inventory keep life-support reaction-wheel science | S3 | S6 |  |
| `landingLeg1` | LT-1 Landing Struts | Ground |  | 0.05 | **yes** | legs |  | S4 | S4 |  |
| `landingLeg1-2` | LT-2 Landing Strut | Ground |  | 0.1 | **yes** | legs |  | S4 | S4 |  |
| `largeAdapter` | Rockomax Brand Adapter | Structural |  | 0.1 |  |  | variants | S0 | S1 | functional |
| `largeAdapter2` | Rockomax Brand Adapter 02 | Structural |  | 0.08 |  |  | variants | S0 | S1 | functional |
| `largeFanBlade` | R-25 Ducted Fan Blade | Aero | BG | 0.12 |  | control-surface | keep variants | S5 | S5 |  |
| `largeHeliBlade` | Helicopter Blade Type S | Aero | BG | 0.18 |  | control-surface | keep variants | S5 | S5 |  |
| `largePropeller` | Propeller Blade Type S | Aero | BG | 0.12 |  | control-surface | keep variants | S5 | S5 |  |
| `largeSolarPanel` | Gigantor XL Solar Array | Electrical |  | 0.3 | **yes** | solar-deploy |  | S4 | S4 |  |
| `launchClamp1` | TT18-A Launch Stability Enhancer | Structural |  | 0.1 |  | launch-clamp |  | S2 | S2 |  |
| `linearRcs` | Place-Anywhere 7 Linear RCS Port | Control |  | 0.02 | **yes** | rcs |  | S2 | S2 |  |
| `liquidEngine` | LV-T30 "Reliant" Liquid Fuel Engine | (not offered) |  | 1.25 |  |  | alternator engine-atm engine-fx jettison | S0 | S2 |  |
| `liquidEngine.v2` | LV-T30 "Reliant" Liquid Fuel Engine | Engine |  | 1.25 | **yes** |  | alternator engine-atm engine-fx jettison variants | S0 | S2 | functional |
| `liquidEngine2` | LV-T45 "Swivel" Liquid Fuel Engine | (not offered) |  | 1.5 |  |  | alternator engine-atm engine-fx gimbal jettison | S0 | S2 |  |
| `liquidEngine2-2.v2` | RE-L10 "Poodle" Liquid Fuel Engine | Engine |  | 1.75 | **yes** |  | alternator engine-atm engine-fx gimbal jettison keep variants | S0 | S2 | functional |
| `liquidEngine2.v2` | LV-T45 "Swivel" Liquid Fuel Engine | Engine |  | 1.5 | **yes** |  | alternator engine-atm engine-fx gimbal jettison keep variants | S0 | S2 | functional |
| `liquidEngine3.v2` | LV-909 "Terrier" Liquid Fuel Engine | Engine |  | 0.5 | **yes** |  | engine-atm engine-fx gimbal jettison variants | S0 | S2 | functional |
| `liquidEngineMainsail.v2` | RE-M3 "Mainsail" Liquid Fuel Engine | Engine |  | 6 | **yes** |  | alternator engine-atm engine-fx gimbal jettison keep variants | S0 | S2 | functional |
| `liquidEngineMini.v2` | 48-7S "Spark" Liquid Fuel Engine | Engine |  | 0.13 | **yes** |  | engine-atm engine-fx gimbal jettison variants | S0 | S2 | functional |
| `longAntenna` | Communotron 16 | Communication |  | 0.005 | **yes** | comms deploy |  | S4 | S4 |  |
| `mGripPad` | GP-036 Grip Pad | Structural | BG | 0.018 |  | keep | variants | S1 | S1 |  |
| `mediumDishAntenna` | Communotron DTS-M1 | Communication |  | 0.05 | **yes** | comms deploy |  | S4 | S4 |  |
| `mediumFanBlade` | R-12 Ducted Fan Blade | Aero | BG | 0.035 |  | control-surface | keep variants | S5 | S5 |  |
| `mediumHeliBlade` | Helicopter Blade Type B | Aero | BG | 0.05 |  | control-surface | keep variants | S5 | S5 |  |
| `mediumPropeller` | Propeller Blade Type B | Aero | BG | 0.035 |  | control-surface | keep variants | S5 | S5 |  |
| `microEngine.v2` | LV-1 "Ant" Liquid Fuel Engine | Engine |  | 0.02 | **yes** |  | engine-atm engine-fx variants | S0 | S2 | functional |
| `miniFuelTank` | Oscar-B Fuel Tank | FuelTank |  | 0.025 | **yes** |  |  | S0 | S0 | complete |
| `miniFuselage` | Mk0 Liquid Fuel Fuselage | Propulsion |  | 0.025 | removed |  |  | S0 | S0 | complete |
| `miniIntake` | Small Circular Intake | Aero |  | 0.007 |  | jet |  | S5 | S5 |  |
| `miniJetEngine` | J-20 "Juno" Basic Jet Engine | Engine |  | 0.25 | removed | jet | alternator engine-atm engine-fx | S5 | S5 |  |
| `miniLandingLeg` | LT-05 Micro Landing Strut | Ground |  | 0.015 | **yes** | legs |  | S4 | S4 |  |
| `mk1-3pod` | Mk1-3 Command Pod | Pods |  | 2.6 | **yes** | crew defs | command-full comms inventory keep life-support rcs reaction-wheel science | S3 | S6 |  |
| `mk1pod.v2` | Mk1 Command Pod | Pods |  | 0.8 | **yes** | crew defs | command-full comms inventory keep life-support reaction-wheel science variants | S3 | S6 |  |
| `mk2.1m.AdapterLong` | Mk2 to 1.25m Adapter Long | Propulsion |  | 0.57 |  |  | keep | S0 | S1 | functional |
| `mk2.1m.Bicoupler` | Mk2 Bicoupler | Propulsion |  | 0.29 |  |  | keep | S0 | S1 | functional |
| `mk2CargoBayL` | Mk2 Cargo Bay CRG-08 | Payload |  | 0.5 |  | cargo-bay deploy | keep | S3 | S3 |  |
| `mk2CargoBayS` | Mk2 Cargo Bay CRG-04 | Payload |  | 0.25 |  | cargo-bay deploy | keep | S3 | S3 |  |
| `mk2Cockpit.Inline` | Mk2 Inline Cockpit | Pods |  | 2 | **yes** | crew defs | command-full comms inventory keep life-support reaction-wheel science | S3 | S6 |  |
| `mk2Cockpit.Standard` | Mk2 Cockpit | Pods |  | 2 | **yes** | crew defs | command-full comms inventory keep life-support reaction-wheel science | S3 | S6 |  |
| `mk2CrewCabin` | MK2 Crew Cabin | Utility |  | 2.03 |  | crew inventory science | keep life-support | S6 | S6 |  |
| `mk2DockingPort` | Mk2 Clamp-O-Tron | Coupling |  | 0.3 | **yes** | defs deploy docking | keep | S6 | S6 |  |
| `mk2DroneCore` | MK2 Drone Core | Pods |  | 0.2 | **yes** |  | command-full comms reaction-wheel sas | S0 | S4 | functional |
| `mk2Fuselage` | Mk2 Liquid Fuel Fuselage | Propulsion |  | 0.57 | removed |  | keep | S0 | S1 | functional |
| `mk2FuselageLongLFO` | Mk2 Rocket Fuel Fuselage | Propulsion |  | 0.57 | **yes** |  | keep | S0 | S1 | functional |
| `mk2FuselageShortLFO` | Mk2 Rocket Fuel Fuselage Short | Propulsion |  | 0.29 | **yes** |  | keep | S0 | S1 | functional |
| `mk2FuselageShortLiquid` | Mk2 Liquid Fuel Fuselage Short | Propulsion |  | 0.29 | removed |  | keep | S0 | S1 | functional |
| `mk2FuselageShortMono` | Mk2 Monopropellant Tank | Propulsion |  | 0.29 | **yes** | defs | keep | S1 | S1 | functional |
| `mk2LanderCabin` | Mk2 Lander Can | (not offered) |  | 2.5 |  | comms crew defs inventory reaction-wheel science | command-full keep life-support | S6 | S6 |  |
| `mk2LanderCabin.v2` | Mk2 Lander Can | Pods |  | 1.355 | **yes** | crew defs | command-full comms deploy inventory keep life-support reaction-wheel science variants | S3 | S6 |  |
| `mk2SpacePlaneAdapter` | Mk2 to 1.25m Adapter | Propulsion |  | 0.29 |  |  | keep | S0 | S1 | functional |
| `mk3CargoBayL` | Mk3 Cargo Bay CRG-100 | Payload |  | 6 |  | cargo-bay deploy |  | S3 | S3 |  |
| `mk3CargoBayM` | Mk3 Cargo Bay CRG-50 | Payload |  | 3 |  | cargo-bay deploy |  | S3 | S3 |  |
| `mk3CargoBayS` | Mk3 Cargo Bay CRG-25 | Payload |  | 1.5 |  | cargo-bay deploy |  | S3 | S3 |  |
| `mk3CargoRamp` | Mk3 Cargo Ramp | Payload |  | 4 |  | cargo-bay deploy |  | S3 | S3 |  |
| `mk3Cockpit.Shuttle` | Mk3 Cockpit | Pods |  | 3.5 | **yes** | crew defs | command-full comms inventory keep life-support reaction-wheel science | S3 | S6 |  |
| `mk3CrewCabin` | Mk3 Passenger Module | Utility |  | 7.9 |  | crew inventory science | keep life-support | S6 | S6 |  |
| `mk3FuselageLF.100` | Mk3 Liquid Fuel Fuselage Long | FuelTank |  | 7.14 | removed |  |  | S0 | S0 | complete |
| `mk3FuselageLF.25` | Mk3 Liquid Fuel Fuselage Short | FuelTank |  | 1.79 | removed |  |  | S0 | S0 | complete |
| `mk3FuselageLF.50` | Mk3 Liquid Fuel Fuselage | FuelTank |  | 3.57 | removed |  |  | S0 | S0 | complete |
| `mk3FuselageLFO.100` | Mk3 Rocket Fuel Fuselage Long | FuelTank |  | 7.14 | **yes** |  |  | S0 | S0 | complete |
| `mk3FuselageLFO.25` | Mk3 Rocket Fuel Fuselage Short | FuelTank |  | 1.79 | **yes** |  |  | S0 | S0 | complete |
| `mk3FuselageLFO.50` | Mk3 Rocket Fuel Fuselage | FuelTank |  | 3.57 | **yes** |  |  | S0 | S0 | complete |
| `mk3FuselageMONO` | Mk3 Monopropellant Tank | FuelTank |  | 1.4 | **yes** | defs |  | S1 | S1 | complete |
| `monopropMiniSphere` | Stratus-V Minified Monopropellant Tank | Propulsion | MH | 0.01 |  | defs |  | S1 | S1 | complete |
| `nacelleBody` | Engine Nacelle | Aero |  | 0.15 |  | jet | keep | S5 | S5 |  |
| `navLight1` | Navigation Light Mk1 | Utility |  | 0.001 |  | light | variants | S4 | S4 |  |
| `noseCone` | Aerodynamic Nose Cone | Aero |  | 0.03 |  |  | variants | S0 | S1 | functional |
| `noseConeAdapter` | NCS Adapter | Propulsion |  | 0.1 |  |  | keep | S0 | S1 | functional |
| `noseconeTiny` | Tiny Nosecone | Aero | BG | 0.001 |  |  |  | S0 | S0 | complete |
| `noseconeVS` | Very Small Nosecone | Aero | BG | 0.004 |  |  |  | S0 | S0 | complete |
| `nuclearEngine` | LV-N "Nerv" Atomic Rocket Motor | Engine |  | 3 |  |  | alternator engine-atm engine-fx jettison keep | S0 | S2 | functional |
| `omsEngine` | O-10 "Puff" MonoPropellant Fuel Engine | Engine |  | 0.09 | **yes** | defs | engine-atm engine-fx gimbal | S1 | S2 | functional |
| `parachuteDrogue` | Mk25 Parachute | Utility |  | 0.2 |  | parachute |  | S2 | S2 |  |
| `parachuteLarge` | Mk16-XL Parachute | Utility |  | 0.3 |  | parachute |  | S2 | S2 |  |
| `parachuteRadial` | Mk2-R Radial-Mount Parachute | Utility |  | 0.1 |  | parachute |  | S2 | S2 |  |
| `parachuteSingle` | Mk16 Parachute | Utility |  | 0.1 |  | parachute |  | S2 | S2 |  |
| `piston.01` | 3P6 Hydraulic Cylinder | Robotics | BG | 0.16 |  | robotics | variants | S7 | S7 |  |
| `piston.02` | 1P2 Hydraulic Cylinder | Robotics | BG | 0.032 |  | robotics | variants | S7 | S7 |  |
| `piston.03` | 3PT Telescoping Hydraulic Cylinder | Robotics | BG | 0.3 |  | robotics | variants | S7 | S7 |  |
| `piston.04` | 1P4 Telescoping Hydraulic Cylinder | Robotics | BG | 0.048 |  | robotics | variants | S7 | S7 |  |
| `pointyNoseConeA` | Advanced Nose Cone - Type A | Aero |  | 0.075 |  |  | keep variants | S0 | S1 | functional |
| `pointyNoseConeB` | Advanced Nose Cone - Type B | Aero |  | 0.075 |  |  | keep variants | S0 | S1 | functional |
| `probeCoreCube` | Probodobodyne QBE | Pods |  | 0.07 | **yes** |  | command-full comms sas | S0 | S4 | functional |
| `probeCoreHex` | Probodobodyne HECS | (not offered) |  | 0.1 |  | comms reaction-wheel sas | command-full | S4 | S4 |  |
| `probeCoreHex.v2` | Probodobodyne HECS | Pods |  | 0.1 | **yes** |  | command-full comms reaction-wheel sas | S0 | S4 | functional |
| `probeCoreOcto.v2` | Probodobodyne OKTO | Pods |  | 0.1 | **yes** |  | command-full comms reaction-wheel sas | S0 | S4 | functional |
| `probeCoreOcto2.v2` | Probodobodyne OKTO2 | Pods |  | 0.04 | **yes** |  | command-full comms sas | S0 | S4 | functional |
| `probeCoreSphere.v2` | Probodobodyne Stayputnik | Pods |  | 0.05 | **yes** |  | command-full comms | S0 | S4 | functional |
| `probeStackLarge` | RC-L01 Remote Guidance Unit | Pods |  | 0.5 | **yes** |  | command-full comms reaction-wheel sas science | S0 | S4 | functional |
| `probeStackSmall` | RC-001S Remote Guidance Unit | Pods |  | 0.1 | **yes** |  | command-full comms reaction-wheel sas science | S0 | S4 | functional |
| `radPanelEdge` | Radiator Panel (edge) | Thermal |  | 0.03 | **yes** | thermal |  | S4 | S4 |  |
| `radPanelLg` | Radiator Panel (large) | Thermal |  | 0.05 | **yes** | thermal |  | S4 | S4 |  |
| `radPanelSm` | Radiator Panel (small) | Thermal |  | 0.01 | **yes** | thermal |  | S4 | S4 |  |
| `radialDecoupler` | TT-38K Radial Decoupler | Coupling |  | 0.025 | **yes** | decoupler-radial |  | S1 | S1 |  |
| `radialDecoupler1-2` | Hydraulic Detachment Manifold | Coupling |  | 0.4 | **yes** | decoupler-radial |  | S1 | S1 |  |
| `radialDecoupler2` | TT-70 Radial Decoupler | Coupling |  | 0.05 | **yes** | decoupler-radial |  | S1 | S1 |  |
| `radialDrogue` | Mk12-R Radial-Mount Drogue Chute | Utility |  | 0.075 |  | parachute |  | S2 | S2 |  |
| `radialEngineBody` | Engine Pre-cooler | Aero |  | 0.15 |  | jet | keep | S5 | S5 |  |
| `radialEngineMini.v2` | LV-1R "Spider" Liquid Fuel Engine | Engine |  | 0.02 | **yes** |  | engine-atm engine-fx gimbal keep variants | S0 | S2 | functional |
| `radialLiquidEngine1-2` | Mk-55 "Thud" Liquid Fuel Engine | Engine |  | 0.9 | **yes** |  | engine-atm engine-fx gimbal | S0 | S2 | functional |
| `radialRCSTank` | Stratus-V Roundified Monopropellant Tank | FuelTank |  | 0.02 | **yes** | defs |  | S1 | S1 | complete |
| `ramAirIntake` | Adjustable Ramp Intake | Aero |  | 0.06 |  | jet | keep | S5 | S5 |  |
| `rcsTankMini` | FL-R20 RCS Fuel Tank | FuelTank |  | 0.02 | **yes** | defs |  | S1 | S1 | complete |
| `rcsTankRadialLong` | Stratus-V Cylindrified Monopropellant Tank | FuelTank |  | 0.03 | **yes** | defs |  | S1 | S1 | complete |
| `rocketNoseCone.v2` | Protective Rocket Nose Cone Mk7 | (not offered) |  | 0.2 |  |  | variants | S0 | S1 |  |
| `rocketNoseCone.v3` | Protective Rocket Nose Cone Mk7 | Aero |  | 0.2 |  |  | variants | S0 | S1 | functional |
| `rocketNoseConeSize3` | Protective Rocket Nose Cone Mk12A | Aero |  | 0.4 |  |  | variants | S0 | S1 | functional |
| `rocketNoseConeSize4` | Protective Rocket Nose Cone Mk16A | Aero | MH | 0.8 |  |  |  | S0 | S0 | complete |
| `rotoServo.00` | Rotation Servo M-06 | Robotics | BG | 0.016 |  | robotics | variants | S7 | S7 |  |
| `rotoServo.02` | Rotation Servo F-12 | Robotics | BG | 0.06 |  | robotics | variants | S7 | S7 |  |
| `rotoServo.03` | Rotation Servo M-12 | Robotics | BG | 0.08 |  | robotics | variants | S7 | S7 |  |
| `rotoServo.04` | Rotation Servo M-25 | Robotics | BG | 0.48 |  | robotics | variants | S7 | S7 |  |
| `rotor.01` | EM-16 Light Duty Rotor | Robotics | BG | 0.02 |  | engine-plate robotics | variants | S7 | S7 |  |
| `rotor.01s` | EM-16S Light Duty Rotor | Robotics | BG | 0.018 |  | engine-plate robotics | variants | S7 | S7 |  |
| `rotor.02` | EM-32 Standard Rotor | Robotics | BG | 0.1 |  | engine-plate robotics | variants | S7 | S7 |  |
| `rotor.02s` | EM-32S Standard Rotor | Robotics | BG | 0.09 |  | engine-plate robotics | variants | S7 | S7 |  |
| `rotor.03` | EM-64 Heavy Rotor | Robotics | BG | 0.6 |  | engine-plate robotics | variants | S7 | S7 |  |
| `rotor.03s` | EM-64S Heavy Rotor | Robotics | BG | 0.55 |  | engine-plate robotics | variants | S7 | S7 |  |
| `roverBody` | Probodobodyne RoveMate | (not offered) |  | 0.15 |  | comms sas | command-full | S4 | S4 |  |
| `roverBody.v2` | Probodobodyne RoveMate | Pods |  | 0.15 | **yes** |  | command-full comms keep sas variants | S0 | S4 | functional |
| `roverWheel1` | RoveMax Model M1 | Ground |  | 0.075 |  | wheels | keep | S5 | S5 |  |
| `roverWheel2` | RoveMax Model S2 | Ground |  | 0.05 |  | wheels | keep | S5 | S5 |  |
| `roverWheel3` | RoveMax Model XL3 | Ground |  | 1.25 |  | wheels | keep | S5 | S5 |  |
| `roverWheelM1-F` | RoveMax M1-F Rover Wheel | Ground | MH | 0.025 |  | wheels | keep variants | S5 | S5 |  |
| `rtg` | PB-NUK Radioisotope Thermoelectric Generator | Electrical |  | 0.08 | **yes** |  | thermal | S0 | S4 | functional |
| `sGripPad` | GP-004 Grip Pad | Structural | BG | 0.002 |  | keep | variants | S1 | S1 |  |
| `sGripStrip` | GPS-025 Grip Strip | Structural | BG | 0.012 |  | keep |  | S1 | S1 |  |
| `sasModule` | Small Inline Reaction Wheel | Control |  | 0.05 | **yes** | reaction-wheel |  | S2 | S2 |  |
| `science.module` | SC-9001 Science Jr. | Science |  | 0.2 |  | deploy science |  | S4 | S4 |  |
| `seatExternalCmd` | EAS-1 External Command Seat | Pods |  | 0.05 |  | crew eva | life-support | S3 | S6 |  |
| `sensorAccelerometer` | Double-C Seismic Accelerometer | Science |  | 0.005 |  | science |  | S4 | S4 |  |
| `sensorAtmosphere` | Atmospheric Fluid Spectro-Variometer | Science |  | 0.005 |  | science |  | S4 | S4 |  |
| `sensorBarometer` | PresMat Barometer | Science |  | 0.005 |  | science |  | S4 | S4 |  |
| `sensorGravimeter` | GRAVMAX Negative Gravioli Detector | Science |  | 0.005 |  | science |  | S4 | S4 |  |
| `sensorThermometer` | 2HOT Thermometer | Science |  | 0.005 | **yes** | science |  | S4 | S4 |  |
| `sepMotor1` | Sepratron I | Engine |  | 0.0125 | **yes** | defs srb | engine-atm engine-fx | S2 | S2 |  |
| `shockConeIntake` | Shock Cone Intake | Aero |  | 0.12 |  | jet | keep | S5 | S5 |  |
| `smallCargoContainer` | SEQ-3 Cargo Storage Unit | Cargo |  | 0.05 |  | inventory |  | S6 | S6 |  |
| `smallClaw` | Advanced Grabbing Unit Jr. | Coupling |  | 0.03 |  | deploy grapple | keep variants | S6 | S6 |  |
| `smallCtrlSrf` | Elevon 4 | Aero |  | 0.04 |  | control-surface |  | S5 | S5 |  |
| `smallFanBlade` | R-062 Ducted Fan Blade | Aero | BG | 0.01 |  | control-surface | keep variants | S5 | S5 |  |
| `smallHardpoint` | Small Hardpoint | Structural |  | 0.05 |  |  |  | S0 | S0 | complete |
| `smallHeliBlade` | Helicopter Blade Type A | Aero | BG | 0.015 |  | control-surface | keep variants | S5 | S5 |  |
| `smallPropeller` | Propeller Blade Type A | Aero | BG | 0.01 |  | control-surface | keep variants | S5 | S5 |  |
| `smallRadialEngine` | 24-77 "Twitch" Liquid Fuel Engine | (not offered) |  | 0.09 |  |  | engine-atm engine-fx gimbal | S0 | S2 |  |
| `smallRadialEngine.v2` | 24-77 "Twitch" Liquid Fuel Engine | Engine |  | 0.08 | **yes** |  | engine-atm engine-fx gimbal keep variants | S0 | S2 | functional |
| `solarPanelOX10C` | OX-10C Photovoltaic Panels | Electrical |  | 0.09 | **yes** | solar-deploy |  | S4 | S4 |  |
| `solarPanelOX10L` | OX-10L 1x5 Photovoltaic Panels | Electrical |  | 0.09 | **yes** | solar-deploy |  | S4 | S4 |  |
| `solarPanelSP10C` | SP-10C Photovoltaic Panels | Electrical |  | 0.13 |  | solar-deploy |  | S4 | S4 |  |
| `solarPanelSP10L` | SP-10L 1x5 Photovoltaic Panels | Electrical |  | 0.13 |  | solar-deploy |  | S4 | S4 |  |
| `solarPanels1` | SP-W 3x2 Photovoltaic Panels | Electrical |  | 0.025 | **yes** | solar-deploy |  | S4 | S4 |  |
| `solarPanels2` | SP-L 1x6 Photovoltaic Panels | Electrical |  | 0.025 | **yes** | solar-deploy |  | S4 | S4 |  |
| `solarPanels3` | OX-4W 3x2 Photovoltaic Panels | Electrical |  | 0.0175 | **yes** | solar-deploy |  | S4 | S4 |  |
| `solarPanels4` | OX-4L 1x6 Photovoltaic Panels | Electrical |  | 0.0175 | **yes** | solar-deploy |  | S4 | S4 |  |
| `solarPanels5` | OX-STAT Photovoltaic Panels | Electrical |  | 0.005 | **yes** |  |  | S0 | S0 | complete |
| `solidBooster.sm.v2` | RT-5 "Flea" Solid Fuel Booster | Engine |  | 0.45 | **yes** | defs srb | engine-atm engine-fx jettison variants | S2 | S2 |  |
| `solidBooster.v2` | RT-10 "Hammer" Solid Fuel Booster | Engine |  | 0.75 | **yes** | defs srb | engine-atm engine-fx jettison variants | S2 | S2 |  |
| `solidBooster1-1` | BACC "Thumper" Solid Fuel Booster | Engine |  | 1.5 | **yes** | defs srb | engine-atm engine-fx | S2 | S2 |  |
| `spotLight1` | Illuminator Mk1 | (not offered) |  | 0.015 |  | light |  | S4 | S4 |  |
| `spotLight1.v2` | Illuminator Mk1 | Utility |  | 0.015 | **yes** | light | variants | S4 | S4 |  |
| `spotLight2` | Illuminator Mk2 | (not offered) |  | 0.015 |  | light |  | S4 | S4 |  |
| `spotLight2.v2` | Illuminator Mk2 | Utility |  | 0.015 |  | light | variants | S4 | S4 |  |
| `spotLight3` | Spotlight Mk1 | Utility |  | 0.005 |  | light | variants | S4 | S4 |  |
| `stackBiCoupler.v2` | TVR-200 Stack Bi-Coupler | Structural |  | 0.1 |  |  | variants | S0 | S1 | functional |
| `stackPoint1` | BZ-52 Radial Attachment Point | Structural |  | 0.04 |  |  |  | S0 | S0 | complete |
| `stackQuadCoupler` | TVR-2160C Mk2 Stack Quad-Coupler | Structural |  | 0.175 |  |  | variants | S0 | S1 | functional |
| `stackTriCoupler.v2` | TVR-1180C Mk1 Stack Tri-Coupler | Structural |  | 0.15 |  |  | variants | S0 | S1 | functional |
| `standardNoseCone` | Small Nose Cone | Aero |  | 0.01 |  |  | keep | S0 | S1 | functional |
| `stationHub` | Rockomax HubMax Multi-Point Connector | Structural |  | 1.5 |  |  |  | S0 | S0 | complete |
| `stripLight1` | Lightstrip Mk1 | Utility |  | 0.001 |  | light | variants | S4 | S4 |  |
| `structuralIBeam1` | M-Beam 650 I-Beam | Structural |  | 0.08 |  |  |  | S0 | S0 | complete |
| `structuralIBeam2` | M-Beam 200 I-Beam | Structural |  | 0.375 |  |  |  | S0 | S0 | complete |
| `structuralIBeam3` | M-Beam 200 I-Beam Pocket Edition | Structural |  | 0.1875 |  |  |  | S0 | S0 | complete |
| `structuralMiniNode` | The Not-Rockomax Micronode | Structural |  | 0.15 |  |  |  | S0 | S0 | complete |
| `structuralPanel1` | M-1x1 Structural Panel | Structural |  | 0.075 |  |  |  | S0 | S0 | complete |
| `structuralPanel2` | M-2x2 Structural Panel | Structural |  | 0.3 |  |  |  | S0 | S0 | complete |
| `structuralPylon` | Structural Pylon | Structural |  | 0.2 |  |  |  | S0 | S0 | complete |
| `structuralWing` | Structural Wing Type A | Aero |  | 0.1 |  | keep |  | S1 | S1 |  |
| `structuralWing2` | Structural Wing Type B | Aero |  | 0.1 |  | keep |  | S1 | S1 |  |
| `structuralWing3` | Structural Wing Type C | Aero |  | 0.05 |  | keep |  | S1 | S1 |  |
| `structuralWing4` | Structural Wing Type D | Aero |  | 0.025 |  | keep |  | S1 | S1 |  |
| `strutConnector` | EAS-4 Strut Connector | Structural |  | 0.05 |  | strut | variants | S1 | S1 |  |
| `strutCube` | Cubic Octagonal Strut | Structural |  | 0.001 |  |  |  | S0 | S0 | complete |
| `strutOcto` | Octagonal Strut | Structural |  | 0.001 |  |  |  | S0 | S0 | complete |
| `sweptWing` | Swept Wings | Aero |  | 0.275 |  | keep |  | S1 | S1 |  |
| `sweptWing1` | Swept Wing Type A | Aero |  | 0.113 |  | keep |  | S1 | S1 |  |
| `sweptWing2` | Swept Wing Type B | Aero |  | 0.226 |  | keep |  | S1 | S1 |  |
| `tailfin` | Tail Fin | Aero |  | 0.125 |  | control-surface |  | S5 | S5 |  |
| `telescopicLadder` | Kelus Mobility Enhancer | Utility |  | 0.005 |  | deploy |  | S3 | S3 |  |
| `telescopicLadderBay` | Kelus-LV Bay Mobility Enhancer | Utility |  | 0.005 |  | deploy |  | S3 | S3 |  |
| `toroidalAerospike` | T-1 Toroidal Aerospike "Dart" Liquid Fuel Engine | Engine |  | 1 | **yes** |  | alternator engine-atm engine-fx jettison | S0 | S2 | functional |
| `trussAdapter` | Modular Girder Adapter | Structural |  | 0.25 |  |  |  | S0 | S0 | complete |
| `trussPiece1x` | Modular Girder Segment | Structural |  | 0.125 |  |  |  | S0 | S0 | complete |
| `trussPiece3x` | Modular Girder Segment XL | Structural |  | 0.375 |  |  |  | S0 | S0 | complete |
| `turboFanEngine` | J-X4 "Whiplash" Turbo Ramjet Engine | Engine |  | 1.8 | removed | jet | alternator engine-atm engine-fx gimbal | S5 | S5 |  |
| `turboFanSize2` | J-90 "Goliath" Turbofan Engine | Engine |  | 4.5 | removed | jet | alternator deploy engine-atm engine-fx jettison keep | S5 | S5 |  |
| `turboJet` | J-404 "Panther" Afterburning Turbofan | Engine |  | 1.2 | removed | jet multimode | alternator engine-atm engine-fx gimbal keep | S5 | S5 |  |
| `vernierEngine` | Vernor Engine | Control |  | 0.08 | **yes** | rcs |  | S2 | S2 |  |
| `wheelMed` | TR-2L Ruggedized Vehicular Wheel | Ground |  | 0.105 |  | wheels |  | S5 | S5 |  |
| `wingConnector` | Wing Connector Type A | Aero |  | 0.2 |  | keep |  | S1 | S1 |  |
| `wingConnector2` | Wing Connector Type B | Aero |  | 0.2 |  | keep |  | S1 | S1 |  |
| `wingConnector3` | Wing Connector Type C | Aero |  | 0.1 |  | keep |  | S1 | S1 |  |
| `wingConnector4` | Wing Connector Type D | Aero |  | 0.05 |  | keep |  | S1 | S1 |  |
| `wingConnector5` | Wing Connector Type E | Aero |  | 0.05 |  | keep |  | S1 | S1 |  |
| `wingShuttleDelta` | Big-S Delta Wing | Aero |  | 0.5 |  | keep |  | S1 | S1 |  |
| `wingShuttleElevon1` | Big-S Elevon 1 | Aero |  | 0.15 |  | control-surface |  | S5 | S5 |  |
| `wingShuttleElevon2` | Big-S Elevon 2 | Aero |  | 0.23 |  | control-surface |  | S5 | S5 |  |
| `wingShuttleRudder` | Big-S Spaceplane Tail Fin | Aero |  | 0.45 |  | control-surface |  | S5 | S5 |  |
| `wingShuttleStrake` | Big-S Wing Strake | Aero |  | 0.1 |  | keep |  | S1 | S1 |  |
| `wingStrake` | Wing Strake | Aero |  | 0.05 |  | keep |  | S1 | S1 |  |
| `winglet` | AV-T1 Winglet | Aero |  | 0.037 |  | keep |  | S1 | S1 |  |
| `winglet3` | Delta-Deluxe Winglet | Aero |  | 0.078 |  | control-surface |  | S5 | S5 |  |
| `xenonTank` | PB-X150 Xenon Container | FuelTank |  | 0.024 | **yes** | defs |  | S1 | S1 | complete |
| `xenonTankLarge` | PB-X750 Xenon Container | FuelTank |  | 0.19 | **yes** | defs |  | S1 | S1 | complete |
| `xenonTankRadial` | PB-X50R Xenon Container | FuelTank |  | 0.0135 | **yes** | defs |  | S1 | S1 | complete |
<!-- /census:parts -->

## Appendix B. Attach nodes, variants, physics

<!-- census:nodes -->
| Attach nodes come from | Parts | For example |
|---|---:|---|
| cfg | 405 | `AdvancedCanard`, `CanardController`, `CargoStorageUnit`, `CircularIntake`, … |
| cfg+model | 8 | `EquiTriangle0`, `EquiTriangle1`, `EquiTriangle1p5`, `EquiTriangle2`, … |
| cfg+model+module | 13 | `EnginePlate1p5`, `EnginePlate2`, `EnginePlate3`, `EnginePlate4`, … |
| cfg+module | 20 | `LiquidEngineKE-1`, `LiquidEngineLV-T91`, `LiquidEngineLV-TX87`, `LiquidEngineRE-I2`, … |
| none | 15 | `DeployedCentralStation`, `DeployedGoExOb`, `DeployedIONExp`, `DeployedRTG`, … |

`cfg`: `node_stack_*` / `node_attach` values. `model`: `NODE { transform = … }`, placed from the model. `module`: a variant with `NODES`, `ModuleDynamicNodes`, or a fairing's interstage nodes.

Variants: 160 player parts have `ModulePartVariants`; in 12 a variant changes mass, in 7 cost, in 20 it moves attach nodes, in 51 it switches model objects; 109 change textures only.

Physics: 45 player parts are `PhysicsSignificance = 1` (no rigid body; mass goes to the parent). 37 set `fuelCrossFeed = False`. Drag cubes: 53 give one in the config; 461 of 461 have one cached in this install's `PartDatabase.cfg`.
<!-- /census:nodes -->

## Appendix C. Module co-occurrence

Player parts only.

<!-- census:cooccurrence -->
**Parts with an engine module: 44 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleGimbal` | 25 |
| `ModuleAlternator` | 21 |
| `FXModuleAnimateThrottle` | 30 |
| `ModuleSurfaceFX` | 33 |
| `ModuleJettison` | 22 |
| `MultiModeEngine` | 2 |
| `ModuleAnimateHeat` | 3 |
| `ModuleAnimateGeneric` | 2 |
| `ModuleResourceIntake` | 1 |
| `ModulePartVariants` | 20 |
| `ModuleTestSubject` | 36 |
| `FXModuleLookAtConstraint` | 8 |
| `ModuleCargoPart` | 24 |

Engine parts by what they burn: LiquidFuel + Oxidizer 24; LiquidFuel + IntakeAir 6; SolidFuel 12; MonoPropellant 1; XenonGas + ElectricCharge 1; LiquidFuel alone 1. Carrying their own propellant as a `RESOURCE`: 14. With more than one engine module: 2. Gimbal and alternator: 14; gimbal only: 11; alternator only: 7; neither: 12.

**Crewed command parts (`ModuleCommand`, `minimumCrew` > 0): 15 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleReactionWheel` | 11 |
| `ModuleScienceContainer` | 15 |
| `ModuleScienceExperiment` | 15 |
| `ModuleDataTransmitter` | 15 |
| `ModuleRCSFX` | 2 |
| `ModuleProbeControlPoint` | 3 |
| `ModuleInventoryPart` | 14 |
| `ModuleLiftingSurface` | 4 |
| `ModuleConductionMultiplier` | 6 |
| `ModuleColorChanger` | 15 |
| `ModuleAnimateGeneric` | 1 |
| `ModulePartVariants` | 2 |
| `FlagDecal` | 12 |
| `ModuleCargoPart` | 13 |

**Uncrewed command parts (`ModuleCommand`, `minimumCrew` = 0): 12 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleReactionWheel` | 8 |
| `ModuleSAS` | 11 |
| `ModuleScienceContainer` | 4 |
| `ModuleDataTransmitter` | 12 |
| `ModuleKerbNetAccess` | 12 |
| `ModuleProbeControlPoint` | 2 |
| `ModulePartVariants` | 1 |
| `FlagDecal` | 1 |
| `ModuleCargoPart` | 12 |

Command parts holding ElectricCharge: 27 of 27; holding MonoPropellant: 11. Parts with `CrewCapacity` > 0: 21 (6 of them with no `ModuleCommand`); with an `INTERNAL` (IVA): 21.

**Parts with `ModuleDecouple` or `ModuleAnchoredDecoupler`: 32 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleToggleCrossfeed` | 18 |
| `ModuleAblator` | 8 |
| `ModuleJettison` | 10 |
| `ModuleDynamicNodes` | 5 |
| `ModulePartVariants` | 18 |
| `ModuleLiftingSurface` | 5 |

**Parts with `ModuleWheelBase`: 14 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleWheelSuspension` | 14 |
| `ModuleWheelDamage` | 14 |
| `ModuleWheelDeployment` | 8 |
| `ModuleWheelBrakes` | 10 |
| `ModuleWheelSteering` | 7 |
| `ModuleWheelMotor` | 4 |
| `ModuleWheelMotorSteering` | 1 |
| `ModuleWheelLock` | 3 |
| `ModuleWheelBogey` | 4 |
| `ModuleStatusLight` | 4 |
| `ModuleLight` | 4 |
| `FXModuleLookAtConstraint` | 8 |
| `FXModuleConstrainPosition` | 2 |

**Parts with `ModuleDataTransmitter`: 38 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleDeployableAntenna` | 5 |
| `ModuleCommand` | 27 |
| `ModuleAnimateGeneric` | 1 |

**Parts with `ModuleAnimateGeneric`: 20 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleCargoBay` | 8 |
| `ModuleScienceExperiment` | 3 |
| `ModuleCommand` | 1 |
| `ModuleEnginesFX` | 2 |
| `ModuleResourceIntake` | 1 |
| `ModuleDockingNode` | 4 |
| `ModuleColorChanger` | 4 |
| `ModuleDataTransmitter` | 1 |

**Parts with `ModuleLiftingSurface`: 41 parts.** Of those, with:

| Module | Parts |
|---|---:|
| `ModuleCommand` | 4 |
| `ModuleAblator` | 5 |
| `ModuleCargoBay` | 2 |
<!-- /census:cooccurrence -->
