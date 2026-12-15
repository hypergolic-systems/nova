# Power

Electrical power: the vessel's bus, batteries, what generates power (solar panels, RTGs, fuel cells), what consumes it and who is served first when there is not enough, what each kind of device does when it is short, and what the player sees and controls in flight and in the editor. How rules are written and kept: [`README.md`](README.md). Cryocoolers are in [`tanks.md`](tanks.md) (TANK-13 to TANK-15); the ion engine is ENG-18 in [`engines.md`](engines.md); which battery drains first is STAGE-25 in [`staging.md`](staging.md).

Units: electric charge is joules (J), its rate watts (W). 1 Wh = 3600 J.

Paths, unless written in full:
- *old code*: `legacy/Nova.Core/…` and `legacy/Nova/…`; *old data*: `legacy/configs/overrides/…`
- *old UI*: commit `e18fcaa` (the old design, before the monorepo), `ui/apps/nova/src/components/…` (`git show e18fcaa:<path>`)

The old power model is `Nova.Core/Systems/ProcessFlowSystem.cs` (one LP over the vessel's electrical devices and batteries, with priority classes) plus the components in `Nova.Core/Components/Electrical/`, `Control/`, `Propulsion/ReactionWheel.cs`. Its numbers were set in three commits on `main` whose messages state the design intent: `83e8a03` (physical units for solar, batteries and lights), `582d622` (fuel cell, avionics, battery rebalance) and `7668c43` (reaction wheels).

## 1. The bus

**POW-1 · Inherited.** A vessel has one electrical bus. Every battery, generator and consumer on the vessel is on it, wherever it sits on the craft; there is no wiring. (Which battery is drawn on first is STAGE-25.) Stored charge is joules; every flow is watts.
Source: `Systems/ProcessFlowSystem.cs` (header: "Single vessel-wide pool per resource — no topology"); `Resources/Resource.cs` (Electric Charge's unit).

**POW-2 · Inherited.** Generation is used before batteries are drawn on. Surplus generation charges the batteries; once they are full, generators are turned down to what is used. Power is never wasted or vented.
Source: `ProcessFlowSystem.cs` (conservation per resource; `CleanupSupplyFill` minimises battery supply and fill once every device is set). The solver's statement of it: `specs/solver-spec.md` R3, R4.

## 2. Batteries

**POW-3 · Inherited.** A battery is launched full.
Source: `Components/Electrical/Battery.cs` (constructor: "default: full"); every old battery patch sets `value` equal to `capacity`.

**POW-4 · Inherited.** A battery charges and discharges at most at its rated rate, which is its capacity over one hour (a Z-100: 900 kJ, 250 W). A vessel's batteries together supply at most the sum of their rates, so a small pod's battery alone cannot carry a large load.
Source: `ComponentFactory.cs` `CreateBattery` (`maxRate` is the buffer's `MaxRateIn` and `MaxRateOut`); `ProcessFlowSystem.cs` `ResetPerTickBounds` (supply bounded by the sum of `MaxRateOut` over batteries with charge); old data (every `maxRate` = `capacity` ÷ 3600); commit `582d622` ("Per-cfg `maxRate` at 1C, capped at the 10 kW LP envelope ceiling").

**POW-5 · Inherited.** Each part's battery holds the old design's capacity:

| Kind | Part | Stock units of ElectricCharge | Capacity, kJ | Capacity, Wh | Capacity ÷ 180 kJ/kg, kg | kJ per stock unit | Avionics, W (POW-19) | Hours on avionics alone |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Battery | Z-100 Rechargeable Battery Pack (`batteryPack`) | 100 | 900 | 250 | 5 | 9 | — | — |
| Battery | Z-200 Rechargeable Battery Bank (`batteryBankMini`) | 200 | 1800 | 500 | 10 | 9 | — | — |
| Battery | Z-400 Rechargeable Battery (`ksp.r.largeBatteryPack`) | 400 | 3600 | 1000 | 20 | 9 | — | — |
| Battery | Z-1k Rechargeable Battery Bank (`batteryBank`) | 1000 | 9000 | 2500 | 50 | 9 | — | — |
| Battery | Z-4K Rechargeable Battery Bank (`batteryBankLarge`) | 4000 | 36000 | 10000 | 200 | 9 | — | — |
| Probe core | Probodobodyne QBE (`probeCoreCube`) | 5 | 180 | 50 | 1 | 36 | 2 | 25.0 |
| Probe core | RC-XS1 Remote Guidance Unit (`restock-drone-core-0625-1`) | 10 | 180 | 50 | 1 | 18 | 2 | 25.0 |
| Probe core | RC-001S Remote Guidance Unit (`probeStackSmall`) | 15 | 180 | 50 | 1 | 12 | 8 | 6.2 |
| Probe core | Probodobodyne Stayputnik (`probeCoreSphere.v2`) | 10 | 360 | 100 | 2 | 36 | 10 | 10.0 |
| Probe core | Probodobodyne OKTO (`probeCoreOcto.v2`) | 10 | 360 | 100 | 2 | 36 | 5 | 20.0 |
| Probe core | Probodobodyne HECS (`probeCoreHex.v2`) | 10 | 360 | 100 | 2 | 36 | 8 | 12.5 |
| Probe core | RC-L01 Remote Guidance Unit (`probeStackLarge`) | 30 | 360 | 100 | 2 | 12 | 25 | 4.0 |
| Probe core | RC-M001 Remote Guidance Unit (`restock-drone-core-1875-1`) | 20 | 360 | 100 | 2 | 18 | 8 | 12.5 |
| Probe core | Probodobodyne HECS2 (`HECS2.ProbeCore`) | 1000 | 900 | 250 | 5 | 0.9 | 15 | 16.7 |
| Probe core | MK2 Drone Core (`mk2DroneCore`) | 250 | 900 | 250 | 5 | 3.6 | 20 | 12.5 |
| Probe core | Probodobodyne RoveMate (`roverBody.v2`) | 120 | 900 | 250 | 5 | 7.5 | 25 | 10.0 |
| Probe core | RC-XL001 Remote Guidance Unit (`restock-drone-core-375-1`) | 80 | 1800 | 500 | 10 | 22.5 | 40 | 12.5 |
| Probe core | MPO Probe (`MpoProbe`) | 1000 | 9000 | 2500 | 50 | 9 | 30 | 83.3 |
| Probe core | MTM Stage (`MtmStage`) | 4000 | 18000 | 5000 | 100 | 4.5 | 40 | 125.0 |
| Crewed | Mk1 Command Pod (`mk1pod.v2`) | 50 | 900 | 250 | 5 | 18 | 75 | 3.3 |
| Crewed | SP-1 'Clementine' Reentry Module (`restock-pod-sphere-1`) | 50 | 900 | 250 | 5 | 18 | 75 | 3.3 |
| Crewed | Mk1 Cockpit (`Mark1Cockpit`) | 50 | 1800 | 500 | 10 | 36 | 50 | 10.0 |
| Crewed | Mk1 Inline Cockpit (`Mark2Cockpit`) | 50 | 1800 | 500 | 10 | 36 | 75 | 6.7 |
| Crewed | SP-2 'Tangerine' Reentry Module (`restock-pod-sphere-2`) | 50 | 1800 | 500 | 10 | 36 | 100 | 5.0 |
| Crewed | Mk1 Lander Can (`landerCabinSmall`) | 50 | 2700 | 750 | 15 | 54 | 60 | 12.5 |
| Crewed | SP-3 'Mandarin' Reentry Module (`restock-pod-sphere-3`) | 50 | 2700 | 750 | 15 | 54 | 125 | 6.0 |
| Crewed | Mk2 Cockpit (`mk2Cockpit.Standard`) | 150 | 3600 | 1000 | 20 | 24 | 75 | 13.3 |
| Crewed | Mk2 Lander Can (`mk2LanderCabin.v2`) | 100 | 3600 | 1000 | 20 | 36 | 75 | 13.3 |
| Crewed | Mk2 'Acorn' Command Pod (`restock-mk2-pod`) | 100 | 3600 | 1000 | 20 | 36 | 75 | 13.3 |
| Crewed | Mk2 Inline Cockpit (`mk2Cockpit.Inline`) | 150 | 4500 | 1250 | 25 | 30 | 75 | 16.7 |
| Crewed | PPD-12 Cupola Module (`cupola`) | 200 | 5400 | 1500 | 30 | 27 | 100 | 15.0 |
| Crewed | Mk1-3 Command Pod (`mk1-3pod`) | 150 | 9000 | 2500 | 50 | 60 | 150 | 16.7 |
| Crewed | Mk3 Cockpit (`mk3Cockpit.Shuttle`) | 500 | 9000 | 2500 | 50 | 18 | 100 | 25.0 |

Source: old data `electrical/*.cfg` (`NovaBatteryModule` `capacity`); stock units as the definitions' comments give them (`data/Parts`, `[battery]`). Every capacity is a whole number of kilograms of battery at 180 kJ/kg, and its rate is one hour (POW-4). The sizes are designed, not a scaling slip, and are not to be put on a rule of so many kJ per stock unit; DEC-22 records it for the owner. The evidence:

- *The old sizes follow one rule, and it is not stock's units.* Every old capacity, batteries included, is a round mass of battery at 50 Wh/kg (180 kJ/kg): 1, 2, 5, 10, 15, 20, 25, 30, 50, 100 or 200 kg (the table's sixth column). For the five battery parts that mass is the part's own, which is why they are also 9 kJ per stock unit: stock's batteries hold 20 units per kilogram. Pods and cores were never mass-based in stock, so a 9 kJ per stock unit rule inferred from the battery parts does not describe them.
- *The commits say the sizes were chosen by class.* `83e8a03`: "Embedded batteries on probe cores, drone cores, rover body, cockpits, and crew pods sized by a representative battery mass (5–50 kg depending on part role; cockpits get more headroom for life support than probe cores). Specialty BepiColombo-class probes (MpoProbe, MtmStage) sized for science orbiter mission profiles." `582d622`: "Batteries — rebalanced to 50 Wh/kg … Capacities quartered across the board" (every value is exactly a quarter of `83e8a03`'s). `dcfa3bf`, adding the ReStock Plus pods and cores: "Battery capacity hand-tuned per size class (not from stock units — mirrors mk1pod_v2/HECS2 sizing, which doesn't scale linearly from stock either)", and the three SP pods' avionics "scaled with crew slot count (75/100/125 W)", with batteries 250, 500 and 750 Wh to match.
- *The classes are consistent:* small cores 50 Wh (QBE, RC-XS1, RC-001S); cores 100 Wh (Stayputnik, OKTO, HECS, RC-L01, RC-M001); large cores 250 Wh (HECS2, MK2 Drone Core, RoveMate) and 500 Wh (RC-XL001); one-seat capsules 250 Wh (Mk1, SP-1); cockpits and larger cabins in steps of 250 Wh up to 2500 Wh (Mk1-3, Mk3 Cockpit); the two science probes 2500 and 5000 Wh.
- *What 9 kJ per stock unit would do to them:* the SP-1, SP-2 and SP-3 would hold the same 450 kJ although they seat one, two and three; the HECS2 (a probe core) would hold 9 MJ, more than the Mk1-3 pod (1.35 MJ) and as much as a Z-1k; the MTM stage as much as a Z-4K; a Mk1 pod's battery would carry its own avionics for 1.7 h instead of 3.3 h.
- *Nothing in the patch files comments on a battery*, so the sizes can look accidental. The HECS2 (0.9 kJ per stock unit) was the one value `tools/stock-census/README.md` §10.1 thought "looks like a slip by itself"; `dcfa3bf` names it as a deliberate reference size.

Read this way, every value in the table is deliberate and none is a scaling slip.

**POW-6 · Inherited.** Where a vessel has several batteries, they are one pool: they discharge in proportion to the charge each holds and charge in proportion to the room each has left.
Source: `ProcessFlowSystem.cs` `DistributeBufferRates`.
Where this meets STAGE-25 (Designed): a battery that staging drops earlier is drawn on first and charged last, which the old pooling did not do (it pooled every battery of the vessel alike). For batteries on different stages the two conflict, and STAGE-25 governs; the conflict is DEC-122. Among batteries of the same stage this rule holds both ways: discharge in proportion to charge, charge in proportion to room left (`specs/solver-spec.md` R5), each within its rate (POW-4).

**POW-7 · Provisional.** Each battery has a low-charge alarm: raised when it falls to 10 % of its capacity, cleared when it has risen back to 15 %. While any battery's alarm is raised, the vessel view shows a "Battery charge low" caution on the power section's charge row.
Source: chosen while building. Open: DEC-97.

**POW-8 · Inherited.** In flight the vessel's total charge and each battery have a gauge that turns to a caution below 30 % and to an alert below 10 %.
Source: old UI `SegmentGauge.svelte` (`severity`: below 0.10 alert, below 0.30 warn), used by `power/PowerView.svelte` for the storage total and each battery. The gauge is set exactly when the level crosses a threshold either way; a level exactly on a threshold counts as below it while falling. POW-7's alarm is kept beside it. Open, as POW-7: DEC-97.

## 3. Generation

**POW-9 · Inherited.** Solar panels and their rated power in full sun:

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

Calibrated at 290 W/m² (space-grade gallium arsenide, commit `83e8a03`).
Source: old data `electrical/solarPanel*.cfg` (`chargeRate`, `isTracking`, `animationName`, `retractable`, default true).

**POW-10 · Inherited.** A panel makes power only while its vessel is in sunlight. In orbit the shadow is that of the body orbited, taken as a sphere; a vessel orbiting the Sun is always lit. On the ground it is night while the Sun is below the horizon. Eclipses by other bodies are not modelled, and output does not depend on distance from the Sun.
Source: `Resources/ShadowCalculator.cs` (`IsInShadow`: the body's cylindrical shadow; `orbitingSun` → lit); `Components/VirtualVessel.cs` `UpdateShadowState`, `UpdateSolarDeviceDemand`; `Resources/SolarOptimizer.cs` (no distance term). Eclipses by other bodies: DEC-84.

**POW-11 · Inherited.** How much a vessel's panels give depends on how they face each other, not on where the vessel is actually pointing. The old design assumed the vessel is held at the best attitude for its own panel layout: a fixed panel gives its rating times the cosine of the sun's angle to its face; a tracking panel turns about its axis and gives its rating times the sine of the sun's angle to that axis; the vessel's output is the best total over every direction the sun could be in (200 directions sampled), and each panel is shown its share in proportion to its rating. One panel alone gives its full rating.
Source: `SolarOptimizer.cs` `ComputeOptimalRate`; `VirtualVessel.cs` `ComputeSolarRates`, `DistributeSolarPanelCurrentRates`; `NovaSolarModule.cs` `ExtractPanelDirection` (the panel's face, or its pivot axis for a tracking panel, in the vessel's axes). A fixed panel's face is the face of its `sun_transform`; a tracking panel's axis is the up axis of its `sunPivot` (what the old `NovaSolarModule` read: its `pivotName` default, set by no part); each is turned into the vessel's axes by the panel's rest pose. Only panels that are making power count. One panel alone gives its rating to the spacing of the sampled directions (the old optimiser's own resolution: over 99 % for a fixed panel); four OX-STATs round a stack give between 120 and 128 W of 360. Where KSP has not said which way the panels face: POW-40. Open, as to whether the layout rule is wanted: DEC-98.

**POW-12 · Inherited.** A deployable panel (all but the OX-STAT) is shown extended in the editor and starts a fresh flight folded. It makes power only once fully extended. In flight the player extends it, and retracts it if it is retractable; each takes the length of its animation, and a retracting panel goes on making power until it is folded. The player acts on one panel at a time, or on all the vessel's panels at once (POW-27).
Source: `Nova/Components/NovaDeployableSolarModule.cs` (`OnStart`: editor extended, fresh launch retracted, a save's state restored; `Extend`, `Retract`: refused in flight for a non-retractable panel; `FixedUpdate`: `IsDeployed` flips when the animation ends); `VirtualVessel.cs` `ComputeSolarRates` (a panel that is not deployed gives nothing); `Nova/Telemetry/NovaPartTopic.cs` op `setSolarDeployed` (per panel, symmetry counterparts not included). A command to a panel that is moving is ignored, as the old module ignored it. Whether a panel left extended in the editor launches extended was not settled from the old code (whether the craft file carried the state was not traced); every launch starts folded: DEC-146. Where KSP has not described the animation: POW-42.

**POW-13 · Inherited.** The PB-NUK RTG gives 125 W when new and decays with plutonium-238's half-life of 32 032 days (87.7 years), in steps of 0.1 % of its output, one about every 46.2 days. Its age counts from the first moment it flies, and is saved.
Source: `Components/Electrical/Rtg.cs` (`StepDropFraction`, `StepDurationSeconds`, `DecayFactor`; `ReferenceUT` pinned in flight and saved); old data `electrical/RTG.cfg`. The output is 0.999 to the power of the whole steps since it first flew, a step every half-life × log₂(1/0.999). Its 1875 W of waste heat belongs to the thermal model (`decisions.md` §5).

**POW-14 · Inherited.** Fuel cells burn liquid hydrogen and liquid oxygen from the tanks their stage can draw from (STAGE-17):

| Part | Power, W | Liquid hydrogen at full power, L/s | Liquid oxygen at full power, L/s |
|---|---:|---:|---:|
| Fuel Cell (`FuelCell`) | 2500 | 0.000496 | 0.000231 |
| Fuel Cell Array (`FuelCellArray`) | 12000 | 0.002381 | 0.001111 |

Source: old data `electrical/FuelCell.cfg`, `FuelCellArray.cfg` (`ecOutput`, `lh2Rate`, `loxRate`; "Apollo-class single-stack PEM fuel cell … ~50 W/kg"); `Components/Electrical/FuelCell.cs`.

**POW-15 · Designed.** A fuel cell runs by itself. It starts when the vessel's total battery charge falls below 20 % and stops when it rises above 80 %. On a vessel with no battery it runs all the time. The player has no switch. The thresholds are gameplay in their own right. Their purpose: a fuel cell is not used through an ordinary night. While the panels give nothing the batteries take up the slack until the sun comes back, and the cell starts only when the load is too great for them to last.
Source: owner, 2026-12-13 (DEC-120); before that Inherited from `FuelCell.cs` `OnPreSolve` (`SocOnThreshold`, `SocOffThreshold`: the sum over every battery; "no batteries" → always on); `NovaFuelCellModule.cs` ("The fuel cell is autonomous"). When the vessel's structure changes or a game is loaded, the cell is set afresh as the old code set it on every solve: on below 20 %, off above 80 %. The thresholds are per part, in its definition. Thresholds the player sets, and a switch, are not part of the design (DEC-120).

**POW-16 · Inherited.** A fuel cell holds a small store of reactants of its own, launched full: 1.466 L for the single cell, 5.864 L for the array. It runs from that store and refills it from the tanks at 0.1466 L/s (array 0.5864 L/s) whenever it falls to 10 %, until full. So a cell keeps running for about half an hour after its tanks run dry (33 min for the single cell, 28 min for the array).
Source: `FuelCell.cs` (`Manifold`); `Components/Accumulator.cs` (`RefillOnFraction` 0.10, `RefillOffFraction` 1.00); `ComponentFactory.cs` `CreateFuelCell` ("ships with manifold primed"); old data (`manifoldCapacity`, `refillRate`). The store is saved. Refilling is a load of the low class (POW-18), drawing the reactants from the tanks of the cell's stage in the cell's proportions. (The array's own comment says "same ~33 min runtime"; its numbers give 28 min.)

**POW-17 · Inherited · Withdrawn (DEC-121).** ~~When there is more generation than is used, the old design turned every generator down by the same fraction: solar panels, RTGs and running fuel cells alike.~~ Replaced by POW-41: it was the old solver's want of prioritised sources, not a design.
Source: `ProcessFlowSystem.cs` (generators are devices of the default class `Low`, shared out by `IterateDeviceAlpha` with equal satisfaction); `VirtualVessel.cs` `BuildSolarDevice`, `Rtg.cs`, `FuelCell.cs` (no class given). Withdrawn by the owner, 2026-12-13 (DEC-121).

**POW-41 · Designed.** Sources are used in order. When more power is available than is wanted, a fuel cell is turned down before solar panels and RTGs, including while the cell is switched on: if the sun returns while it runs, the panels carry what they can and the cell is turned down by as much.
Source: owner, 2026-12-13 (DEC-121). Precisely (`specs/solver-spec.md` R1 to R5):
- Loads are served first, by class (POW-18). Producers then run as hard as their output can be taken, in order: solar panels and RTGs first, fuel cells after them. Within each of the two every producer is turned down by the same fraction of what it is asked for (a solar panel is asked for its layout's share in sunlight, POW-11; an RTG for its decayed output, POW-13).
- "Taken" means by a load or by a battery charging. A battery charges at most at its rate (POW-4), the battery staging drops last first (STAGE-25). So a switched-on fuel cell gives the loads' demand plus what the batteries can take, less what panels and RTGs give: with the sun back, the cell is turned down by the panels' output. It reaches nothing only when panels and RTGs alone cover the loads and every battery's charge rate (or the batteries are full). It does not charge batteries in preference to the panels.
- Batteries are drawn on last: never while a producer could still give more (R3, R4), so no battery discharges while a switched-on cell has output to spare; a battery discharges only for what the producers cannot give at their limits, the cell's included. A battery is never charged from another (R4).
- The switch itself is POW-15's, on the batteries' total, and is not affected by any of this.

**POW-40 · Provisional.** Until KSP has said which way every panel of a vessel faces (a server running without KSP), the layout is not known and every panel gives its full rating in sunlight.
Source: chosen while building. Open: DEC-123.

**POW-42 · Provisional.** A panel whose animation KSP has not described unfolds and folds at once. (The old module did the same for a model with no animation.)
Source: old `NovaDeployableSolarModule.cs` `Extend` (`anim == null`). Open: DEC-123.

## 4. Consumers and who is served first

**POW-18 · Inherited.** When the bus cannot supply every consumer, consumers are served by class, a higher class first; a lower class gets only what the higher ones leave. Within a class a shortage is shared so that every consumer gets the same fraction of what it asks. There were three classes, fixed per kind of device:

| Old class | Electrical consumers in it |
|---|---|
| Critical | radiator pumps (POW-24) |
| High | avionics of pods and cores (POW-19); cryocoolers (TANK-15); landing-leg motors (POW-24) |
| Low (the default) | reaction-wheel recharging (POW-22); lights (POW-23); ion engines (ENG-18); the thermometer (POW-24); the test load (POW-21); the refilling of a fuel cell's reactant store (POW-16, a default-class device in the old code) |

Source: `ProcessFlowSystem.cs` (`Priority { Critical, High, Low }`, `IterateDeviceAlpha`: "for each priority P in [Critical, High, Low]", max-min fair within each); `VesselSystems.cs` `AddDevice` (default `Priority.Low`); `Control/Command.cs`, `Control/Probe.cs`, `Propulsion/TankVolume.cs`, `Structural/LandingLeg.cs` (`Priority.High`); `Thermal/Radiator.cs` (`Priority.Critical`); `Propulsion/IonEngine.cs` (its power `Priority.Low`). The solver's statement of it: `specs/solver-spec.md` R1, R2.
Engines draw propellant and no power, and are served between High and Low: where a fuel cell's reactant refill (Low) and an engine draw on the same tanks, the engine is served first, as in the old design, where engines were outside the power problem. The number of classes, and whether they are fixed per kind or set by the player, is DEC-65; fairness within a class is DEC-79.

**POW-19 · Inherited.** Every pod, cockpit and probe core draws power for its avionics all the time, in flight and on the pad: from 2 W (QBE, RC-XS1) to 150 W (Mk1-3). The values are in POW-5's table, and also: OKTO2 5 W.
Source: `Control/Command.cs`, `Control/Probe.cs` (`IdleDraw`, demand 1, `Priority.High`); old data (`idleDraw`); commit `582d622` ("Dragon-class baseline ≈ 75 W; cubesats 1–3 W; crewed pods 50–150 W"). The comment at the head of `Command.cs` calls this "a single Low-priority device"; the code and commit `e5c01c8` put it in `High`.

**POW-20 · Inherited.** Running out of power takes nothing away from the player: a vessel with a pod or probe core can be flown however flat its batteries. Starved avionics only show a lower draw.
Source: `NovaCommandModule.cs`, `NovaProbeModule.cs` (the part is a full control source unconditionally); nothing reads the avionics' delivered power but the power view (`Telemetry/PartFormatter.cs`). The comments disagree with the code: `Command.cs` and `Probe.cs` say a starved flight computer "loses control authority", and commit `e5c01c8` "eventually the vessel loses authority without it"; no code does it. Whether starved avionics should cost control is DEC-99.

**POW-21 · Inherited.** Every pod and probe core has a 1000 W test load the player can switch on in flight, part by part, to drain the bus. It is off at every launch, load and quickload, is never saved, is served in the low class, and is not counted in the editor's budget.
Source: `Command.cs`, `Probe.cs` (`TestLoadRate`, `TestLoadActive`: "Doesn't persist across save/load"); `NovaPartTopic.cs` op `setCommandTestLoad` (flight only); old UI `power/PowerView.svelte` (the LOAD button); old data (`testLoadRate = 1000` on all 29 command parts). Whether it is a player feature at all: DEC-102.

**POW-22 · Inherited.** A reaction wheel draws its rated power for each axis at full torque, so up to three times its rating with all three axes at full. Each wheel has its own energy store of 10 s at its rating, launched full, which it runs from; it recharges from the bus at its rating, starting when the store falls to 10 % and stopping when full. Recharging is in the low class. A wheel loses torque only when its store is empty and the bus cannot keep up, in proportion to what it gets. Ratings are 50 W per kN·m of torque, averaged over the axes:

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
| ReStock Plus: RC-XS1, RC-M001, RC-XL001 | 0.25, 1, 30 | 12.5, 50, 1500 (old data 25, 100, 600: DEC-101) |

Source: `Propulsion/ReactionWheel.cs` (`BufferCapacityJoules` = 10 × `ElectricRate`, `RefillRateWatts`, `Satisfaction`, `PushTapRate`); `Accumulator.cs` (10 % and 100 %); `NovaVesselModule.cs` (torque × `Satisfaction`); old data `electricRate`; commit `7668c43` (the 50 W per kN·m anchor). What drains a wheel's store is the torque attitude control asks of it; who owns attitude control is DEC-18. The three ReStock Plus drone cores' ratings are put at 50 W per kN·m (`tools/stock-census/README.md` §10.1), although commit `dcfa3bf`, which wrote them, says it used stock's own rate × 1000 instead: DEC-101.

**POW-23 · Inherited.** The Illuminator Mk1 spotlight draws 50 W, all the time, from launch. The player has no switch, and in the old mod it gave no light: stock's light module is removed and Nova's does nothing.
Source: `Components/Electrical/Light.cs` (demand always 1); `Nova/Components/NovaLightModule.cs` (empty); old data `electrical/spotLightMk1.cfg` (`!MODULE[ModuleLight]`, `rate = 50`); commit `83e8a03` ("50 W per spotlight"). Whether lights are designed at all: DEC-100.

**POW-24 · Inherited.** Other consumers, and what a shortage does to each:

| Device | Draw | Class | Short of power |
|---|---|---|---|
| Landing legs (LT-1, LT-2, LT-05) | 30, 80, 200 W while moving, nothing at rest | High | the leg moves slower, and stops where it is with no power |
| Radiator pumps (folding radiators) | 2.5 × 10⁻⁶ W per W of cooling: at most 0.0175, 0.0875 and 0.175 W for the three sizes; fixed panels none | Critical | cooling falls with it |
| Thermometer | 10 W while it is observing | Low | nothing: the observation goes on |
| Ion engine | ENG-18 | Low | thrust falls (ENG-18) |
| Avionics | POW-19 | High | nothing (POW-20) |
| Cryocoolers | TANK-13 | High | boil-off rises toward the passive figure (TANK-14) |
| Lights | POW-23 | Low | nothing visible |

Source: `Structural/LandingLeg.cs` (`MotorPowerW`, demand while moving), `Nova/Components/NovaLandingLegModule.cs` (step × `leg.Activity`: "a starved bus freezes the leg in place"); `Thermal/Radiator.cs` (`EcPerWattCooling`); `Science/Thermometer.cs` (demand while active; its satisfaction is read by nothing); old data `structural/LandingLegs.cfg`, `thermal/Radiators.cfg`, `science/sensorThermometer.cfg`. Each draw is set by another system: a leg draws only while it moves, which is the landing legs' (deploy state, the motor's position, physics); a radiator pump's draw is per watt of heat it rejects, which is the thermal model's; the thermometer draws while it observes, which is science's.

**POW-25 · Inherited.** Antennas draw no power: their transmit power is a figure in the link budget, not a load on the bus.
Source: `Components/Communications/Antenna.cs` (no electrical input; `TxPower` used by the link model). (Engines generate none either: ENG-25.)

## 5. What the player sees and does in flight

**POW-26 · Inherited.** The power section has three groups, each with its total:
- *Generation*: solar panels, gathered into a group with its total and its rating now when there is more than one; each panel with what it gives now over what it could give now (zero in shadow or folded); each RTG with its output, a gauge of what is left of its output when new, and the loss expected over the next Kerbin year; each fuel cell with its output over its rating, whether it is running or standing by, and a gauge of its reactant store, lit while refilling.
- *Consumption*: a row for every device: each pod's or core's avionics with its test-load switch, and for the OKTO2 its stored-commands gauge; each reaction wheel, opening to its torque and its energy store; lights; ion engines, with the reason when tripped; radiator pumps; cryocoolers, with their stage control, heat and boil-off; and all landing legs as one row ("Landing Legs (4)") with how many are moving.
- *Storage*: a gauge of the vessel's total charge, stored over capacity and the net rate; then each battery with its gauge, charge and rate.

Rates are shown without a sign: colour says whether power is coming or going. Pointing at a row lights up its part in the scene.
Source: old UI `power/PowerView.svelte`; `Nova.Core/Telemetry/PartFormatter.cs` (frames `S`, `B`, `W`, `L`, `F`, `C`, `P`, `R`, `X`). A different arrangement of the section (storage; supply in the order sources are used; demand in the order served) is set out in POW-61, POW-62 and `specs/ui-design.md` §21; which stands is DEC-147.

**POW-27 · Inherited.** In flight the player can extend or retract each deployable solar panel (POW-12) from its row, and from the solar group extend every folded panel, or retract every extended panel that can be retracted. A panel that is moving shows so until the move ends. The player can also switch each test load (POW-21) and set each cryocooler's stage (TANK-53).
Source: old UI `power/PowerView.svelte` (`setSolarDeployed`, `bulkSetSolarDeployed`: Extend all, Retract all; `setCommandTestLoad`; `cycleCoolerRow`).

## 6. In the editor

**POW-28 · Inherited.** The editor shows the craft's power budget from rated figures: generation (each panel's rating, each fuel cell's rating, each RTG's power when new) against consumption (avionics, each wheel's recharge rating, lights, ion engines at full, cryocoolers at their highest stage, radiator pumps at full, landing-leg motors at full; test loads not counted), and storage as each battery's capacity and their total. Panels are counted at their full rating whatever their orientation.
Source: old UI `power/PowerView.svelte` (`mode = 'editor'`: `generationRate`, `consumptionRate`, the storage rows); old UI `editor/EditorVesselPanel.svelte` (the Power section). A radiator pump counts at its larger cooling (POW-24's table). The budget's words are POW-60.

**POW-60 · Provisional.** The editor's budget says, beside the totals, the balance at rated figures ("Surplus at rated figures 270 W", or a deficit) and how long the batteries alone carry the rated loads with no generation (their capacity over the rated consumption, in the Kerbin calendar; "no battery" with none). Test loads are not counted (POW-21).
Source: chosen while building. Open: DEC-140.

**POW-61 · Provisional.** In flight the loads are listed in the order they are served (POW-18): avionics and cryocoolers first, then lights and test loads; a group says "served first" or "served after"; a consumer that gets less than it asks says so ("gets 325 W of 1.00 kW"), and a fact says how much is not served.
Source: chosen while building. Open: DEC-141.

**POW-62 · Provisional.** A level that belongs to a producer is drawn under its row with the time to its bound: a fuel cell's reactant store (litres, "empty" or "full" in), a moving panel's position ("out" or "folded" in), an RTG's output against new (a percentage).
Source: chosen while building. Open: DEC-144.

## 7. Noted, not rules

- **Units on the way in.** The old data's stock values were rescaled to joules and watts in `83e8a03` (batteries at 720 kJ/kg, then quartered in `582d622` to 180 kJ/kg; solar at 290 W/m²; lights 50 W) and `7668c43` (wheels). Old saves written before those commits are not a concern (no compatibility: `CLAUDE.md`).
- **The OKTO2** is the only part with the probe model (`NovaProbeModule`: a SAS level and a store of commands from the ground) and has no battery (`tools/stock-census/README.md` §10.2 item 4; DEC-68). Its store of commands is command and control, not power (ENG-12).
- **Stock's electricity on two parts.** The two fuel cells keep stock's ElectricCharge buffer in the old data (50 and 300 units); Nova strips every stock resource from a part, so they hold none (`tools/stock-census/README.md` §10.2).
