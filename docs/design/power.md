# Power

Electrical power: the vessel's bus, batteries, what generates power (solar panels, RTGs, fuel cells), what consumes it and who is served first when there is not enough, what each kind of device does when it is short, and what the player sees and controls in flight and in the editor. How rules are written and kept: [`README.md`](README.md). Cryocoolers are in [`tanks.md`](tanks.md) (TANK-13 to TANK-15); the ion engine is ENG-18 in [`engines.md`](engines.md); which battery drains first is STAGE-25 in [`staging.md`](staging.md).

Units: electric charge is joules (J), its rate watts (W). 1 Wh = 3600 J.

Paths, unless written in full:
- *old code*: `mod/Nova.Core/…` and `mod/Nova/…`; *old data*: `configs/overrides/…`
- *old UI*: branch `main`, `ui/apps/nova/src/components/…` (`git show main:<path>`)
- *server*: `crates/nova-server/src/…`; a test named without a file is in the file just cited
- *new UI*: `ui/apps/nova/src/…`; *client*: `mod/Nova.Client/…`; *data*: `data/Parts/…`

The old power model is `Nova.Core/Systems/ProcessFlowSystem.cs` (one LP over the vessel's electrical devices and batteries, with priority classes) plus the components in `Nova.Core/Components/Electrical/`, `Control/`, `Propulsion/ReactionWheel.cs`. Its numbers were set in three commits on `main` whose messages state the design intent: `83e8a03` (physical units for solar, batteries and lights), `582d622` (fuel cell, avionics, battery rebalance) and `7668c43` (reaction wheels).

## 1. The bus

**POW-1 · Inherited · Ported.** A vessel has one electrical bus. Every battery, generator and consumer on the vessel is on it, wherever it sits on the craft; there is no wiring. (Which battery is drawn on first is STAGE-25.) Stored charge is joules; every flow is watts.
Source: `Systems/ProcessFlowSystem.cs` (header: "Single vessel-wide pool per resource — no topology"); `Resources/Resource.cs` (Electric Charge's unit). Port: `resources.rs` ("Electric charge is one vessel-wide node; batteries are stores on it").

**POW-2 · Inherited · Ported.** Generation is used before batteries are drawn on. Surplus generation charges the batteries; once they are full, generators are turned down to what is used. Power is never wasted or vented.
Source: `ProcessFlowSystem.cs` (conservation per resource; `CleanupSupplyFill` minimises battery supply and fill once every device is set). Port: `docs/solver-spec.md` R3, R4; `resources.rs` test `at_rest_only_boil_off_moves_and_the_generator_covers_the_avionics` (an RTG curtailed to what the avionics and a cooler take).

## 2. Batteries

**POW-3 · Inherited · Ported.** A battery is launched full.
Source: `Components/Electrical/Battery.cs` (constructor: "default: full"); every old battery patch sets `value` equal to `capacity`. Port: `world.rs` `launch_craft` (`Level::constant(ut, capacity)`).

**POW-4 · Inherited · Ported.** A battery charges and discharges at most at its rated rate, which is its capacity over one hour (a Z-100: 900 kJ, 250 W). A vessel's batteries together supply at most the sum of their rates, so a small pod's battery alone cannot carry a large load.
Source: `ComponentFactory.cs` `CreateBattery` (`maxRate` is the buffer's `MaxRateIn` and `MaxRateOut`); `ProcessFlowSystem.cs` `ResetPerTickBounds` (supply bounded by the sum of `MaxRateOut` over batteries with charge); old data (every `maxRate` = `capacity` ÷ 3600); commit `582d622` ("Per-cfg `maxRate` at 1C, capped at the 10 kW LP envelope ceiling"). Port: each battery is a store limited to its `max_rate_w` both ways (`resources.rs` `Layout::build`); a load beyond what generation and the batteries' rates give is short, by class (POW-18). Tests: `power_tests.rs` `pow4_no_battery_moves_charge_faster_than_its_rate_and_together_they_supply_no_more_than_the_sum`; `tests/power.rs` `panels_unfold_and_fold_on_the_uis_command_and_a_test_load_switches_pow12_pow21_pow27` (an OKTO's 100 W against a 1000 W test load). The rate is on the power topic (`BatteryCharge.max_rate`).

**POW-5 · Inherited · Ported.** Each part's battery holds the old design's capacity:

| Kind | Part | Stock units of ElectricCharge | Old, kJ | Old, Wh | Old ÷ 180 kJ/kg, kg | Old, kJ per stock unit | `data/` now, kJ | Avionics, W (POW-19) | Old: hours on avionics alone | Now: hours |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Battery | Z-100 Rechargeable Battery Pack (`batteryPack`) | 100 | 900 | 250 | 5 | 9 | same | — | — | — |
| Battery | Z-200 Rechargeable Battery Bank (`batteryBankMini`) | 200 | 1800 | 500 | 10 | 9 | same | — | — | — |
| Battery | Z-400 Rechargeable Battery (`ksp.r.largeBatteryPack`) | 400 | 3600 | 1000 | 20 | 9 | same | — | — | — |
| Battery | Z-1k Rechargeable Battery Bank (`batteryBank`) | 1000 | 9000 | 2500 | 50 | 9 | same | — | — | — |
| Battery | Z-4K Rechargeable Battery Bank (`batteryBankLarge`) | 4000 | 36000 | 10000 | 200 | 9 | same | — | — | — |
| Probe core | Probodobodyne QBE (`probeCoreCube`) | 5 | 180 | 50 | 1 | 36 | same | 2 | 25.0 | 25.0 |
| Probe core | RC-XS1 Remote Guidance Unit (`restock-drone-core-0625-1`) | 10 | 180 | 50 | 1 | 18 | same | 2 | 25.0 | 25.0 |
| Probe core | RC-001S Remote Guidance Unit (`probeStackSmall`) | 15 | 180 | 50 | 1 | 12 | same | 8 | 6.2 | 6.2 |
| Probe core | Probodobodyne Stayputnik (`probeCoreSphere.v2`) | 10 | 360 | 100 | 2 | 36 | same | 10 | 10.0 | 10.0 |
| Probe core | Probodobodyne OKTO (`probeCoreOcto.v2`) | 10 | 360 | 100 | 2 | 36 | same | 5 | 20.0 | 20.0 |
| Probe core | Probodobodyne HECS (`probeCoreHex.v2`) | 10 | 360 | 100 | 2 | 36 | same | 8 | 12.5 | 12.5 |
| Probe core | RC-L01 Remote Guidance Unit (`probeStackLarge`) | 30 | 360 | 100 | 2 | 12 | same | 25 | 4.0 | 4.0 |
| Probe core | RC-M001 Remote Guidance Unit (`restock-drone-core-1875-1`) | 20 | 360 | 100 | 2 | 18 | same | 8 | 12.5 | 12.5 |
| Probe core | Probodobodyne HECS2 (`HECS2.ProbeCore`) | 1000 | 900 | 250 | 5 | 0.9 | same | 15 | 16.7 | 16.7 |
| Probe core | MK2 Drone Core (`mk2DroneCore`) | 250 | 900 | 250 | 5 | 3.6 | same | 20 | 12.5 | 12.5 |
| Probe core | Probodobodyne RoveMate (`roverBody.v2`) | 120 | 900 | 250 | 5 | 7.5 | same | 25 | 10.0 | 10.0 |
| Probe core | RC-XL001 Remote Guidance Unit (`restock-drone-core-375-1`) | 80 | 1800 | 500 | 10 | 22.5 | same | 40 | 12.5 | 12.5 |
| Probe core | MPO Probe (`MpoProbe`) | 1000 | 9000 | 2500 | 50 | 9 | same | 30 | 83.3 | 83.3 |
| Probe core | MTM Stage (`MtmStage`) | 4000 | 18000 | 5000 | 100 | 4.5 | same | 40 | 125.0 | 125.0 |
| Crewed | Mk1 Command Pod (`mk1pod.v2`) | 50 | 900 | 250 | 5 | 18 | same | 75 | 3.3 | 3.3 |
| Crewed | SP-1 'Clementine' Reentry Module (`restock-pod-sphere-1`) | 50 | 900 | 250 | 5 | 18 | same | 75 | 3.3 | 3.3 |
| Crewed | Mk1 Cockpit (`Mark1Cockpit`) | 50 | 1800 | 500 | 10 | 36 | same | 50 | 10.0 | 10.0 |
| Crewed | Mk1 Inline Cockpit (`Mark2Cockpit`) | 50 | 1800 | 500 | 10 | 36 | same | 75 | 6.7 | 6.7 |
| Crewed | SP-2 'Tangerine' Reentry Module (`restock-pod-sphere-2`) | 50 | 1800 | 500 | 10 | 36 | same | 100 | 5.0 | 5.0 |
| Crewed | Mk1 Lander Can (`landerCabinSmall`) | 50 | 2700 | 750 | 15 | 54 | same | 60 | 12.5 | 12.5 |
| Crewed | SP-3 'Mandarin' Reentry Module (`restock-pod-sphere-3`) | 50 | 2700 | 750 | 15 | 54 | same | 125 | 6.0 | 6.0 |
| Crewed | Mk2 Cockpit (`mk2Cockpit.Standard`) | 150 | 3600 | 1000 | 20 | 24 | same | 75 | 13.3 | 13.3 |
| Crewed | Mk2 Lander Can (`mk2LanderCabin.v2`) | 100 | 3600 | 1000 | 20 | 36 | same | 75 | 13.3 | 13.3 |
| Crewed | Mk2 'Acorn' Command Pod (`restock-mk2-pod`) | 100 | 3600 | 1000 | 20 | 36 | same | 75 | 13.3 | 13.3 |
| Crewed | Mk2 Inline Cockpit (`mk2Cockpit.Inline`) | 150 | 4500 | 1250 | 25 | 30 | same | 75 | 16.7 | 16.7 |
| Crewed | PPD-12 Cupola Module (`cupola`) | 200 | 5400 | 1500 | 30 | 27 | same | 100 | 15.0 | 15.0 |
| Crewed | Mk1-3 Command Pod (`mk1-3pod`) | 150 | 9000 | 2500 | 50 | 60 | same | 150 | 16.7 | 16.7 |
| Crewed | Mk3 Cockpit (`mk3Cockpit.Shuttle`) | 500 | 9000 | 2500 | 50 | 18 | same | 100 | 25.0 | 25.0 |

Source: old data `electrical/*.cfg` (`NovaBatteryModule` `capacity`); stock units as the definitions' comments give them (`data/Parts`, `[battery]`). Port: every battery in `data/Parts` holds the old capacity and the old rate. Until 2026-12-13 27 of the 33 did not: `stock-census` had applied a "scaling correction" putting every battery at 9 kJ per stock unit (a `BatteryPerCharge` rule in `crates/stock-census/src/port.rs` `CORRECTIONS`). That correction had been ordered by mistake; it was removed and the definitions regenerated, because the evidence below shows the old sizes were designed, and a port does not change designed values. Tests: `stock-census` `the_checked_in_definitions_are_what_the_converter_writes_and_it_writes_the_same_twice` (every battery a whole number of kilograms at 180 kJ/kg, and an hour), `nova-server` `tests/definitions.rs` `the_shipped_definitions_of_the_slices_seven_parts_are_novas_design_for_them` (the OKTO, 360 kJ). DEC-22 records it for the owner. The evidence:

- *The old sizes follow one rule, and it is not stock's units.* Every old capacity, batteries included, is a round mass of battery at 50 Wh/kg (180 kJ/kg): 1, 2, 5, 10, 15, 20, 25, 30, 50, 100 or 200 kg (the table's sixth column). For the five battery parts that mass is the part's own, which is why they are also 9 kJ per stock unit: stock's batteries hold 20 units per kilogram. Pods and cores were never mass-based in stock, so the 9 kJ rule the converter inferred from the battery parts does not describe them.
- *The commits say the sizes were chosen by class.* `83e8a03`: "Embedded batteries on probe cores, drone cores, rover body, cockpits, and crew pods sized by a representative battery mass (5–50 kg depending on part role; cockpits get more headroom for life support than probe cores). Specialty BepiColombo-class probes (MpoProbe, MtmStage) sized for science orbiter mission profiles." `582d622`: "Batteries — rebalanced to 50 Wh/kg … Capacities quartered across the board" (every value is exactly a quarter of `83e8a03`'s). `dcfa3bf`, adding the ReStock Plus pods and cores: "Battery capacity hand-tuned per size class (not from stock units — mirrors mk1pod_v2/HECS2 sizing, which doesn't scale linearly from stock either)", and the three SP pods' avionics "scaled with crew slot count (75/100/125 W)", with batteries 250, 500 and 750 Wh to match.
- *The classes are consistent:* small cores 50 Wh (QBE, RC-XS1, RC-001S); cores 100 Wh (Stayputnik, OKTO, HECS, RC-L01, RC-M001); large cores 250 Wh (HECS2, MK2 Drone Core, RoveMate) and 500 Wh (RC-XL001); one-seat capsules 250 Wh (Mk1, SP-1); cockpits and larger cabins in steps of 250 Wh up to 2500 Wh (Mk1-3, Mk3 Cockpit); the two science probes 2500 and 5000 Wh.
- *What the correction did to them:* the SP-1, SP-2 and SP-3 held the same 450 kJ although they seat one, two and three; the HECS2 (a probe core) held 9 MJ, more than the Mk1-3 pod (1.35 MJ) and as much as a Z-1k; the MTM stage held as much as a Z-4K; a Mk1 pod's battery carried its own avionics for 1.7 h instead of 3.3 h.
- *Nothing in the patch files comments on a battery*, which is why the converter did not treat them as deliberate. The HECS2 (0.9 kJ per stock unit) was the one value `docs/stock-parts.md` §10.1 thought "looks like a slip by itself"; `dcfa3bf` names it as a deliberate reference size.

Read this way, all 27 corrected values were deliberate and none was a scaling slip; they are the values in the table above.

**POW-6 · Inherited · Differs.** Where a vessel has several batteries, they are one pool: they discharge in proportion to the charge each holds and charge in proportion to the room each has left.
Source: `ProcessFlowSystem.cs` `DistributeBufferRates`. Port: superseded in part by STAGE-25 (Designed): a battery that staging drops earlier is drawn on first and charged last, which the old pooling did not do (it pooled every battery of the vessel alike). The two conflict for batteries on different stages; the server does what STAGE-25, the Designed rule, says, and the conflict is DEC-122. Among batteries of the same stage the old rule holds both ways: discharge in proportion to charge, charge in proportion to room left (`docs/solver-spec.md` R5), each within its rate (POW-4). Tests: `power_tests.rs` `pow6_batteries_of_one_stage_discharge_in_proportion_to_charge_and_charge_in_proportion_to_room`, `pow6_stage25_a_battery_staging_drops_first_is_drawn_first_and_its_gauge_is_its_own_pow8`.

**POW-7 · Provisional · Ported.** Each battery has a low-charge alarm: raised when it falls to 10 % of its capacity, cleared when it has risen back to 15 %. While any battery's alarm is raised, the vessel view shows a "Battery charge low" caution on the power section's charge row.
Source: `catalog.rs` `BATTERY_LOW`, `BATTERY_OK`; `resources.rs` `sync_watches`; test `a_battery_runs_down_through_its_alarm_to_exactly_empty_and_charges_to_exactly_full`; new UI `vessel/adapters/server-build.ts` (the `pwr/low` notice). Open: DEC-97.

**POW-8 · Inherited · Ported.** In flight the vessel's total charge and each battery have a gauge that turns to a caution below 30 % and to an alert below 10 %.
Source: old UI `SegmentGauge.svelte` (`severity`: below 0.10 alert, below 0.30 warn), used by `power/PowerView.svelte` for the storage total and each battery. Port: the server works the gauge out, exactly when the level crosses a threshold either way (watches on each battery and on the batteries' total: `resources.rs` `sync_watches`, `world.rs` `Gauge::of`; a level exactly on a threshold counts as below it while falling), and serves it per battery (`BatteryCharge.gauge`) and for the vessel (`VesselPower.bus`). The new UI shows the bus's caution or alert on the charge row and each battery's on its own row (`vessel/adapters/server-build.ts`). POW-7's alarm is kept beside it. Tests: `resources.rs` `a_battery_runs_down_through_its_alarm_to_exactly_empty_and_charges_to_exactly_full`, `tests/power.rs` `a_battery_alarm_is_raised_at_its_threshold_and_cleared_above_it`, `power_tests.rs` `pow6_stage25_…_pow8` (a booster battery at caution while the total is not). Open, as before: DEC-97.

## 3. Generation

**POW-9 · Inherited · Ported.** Solar panels and their rated power in full sun:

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
Source: old data `electrical/solarPanel*.cfg` (`chargeRate`, `isTracking`, `animationName`, `retractable`, default true). Port: `data/Parts` `[solar]` carries every value; only the OX-STAT is simulated (POW-12).

**POW-10 · Inherited · Ported.** A panel makes power only while its vessel is in sunlight. In orbit the shadow is that of the body orbited, taken as a sphere; a vessel orbiting the Sun is always lit. On the ground it is night while the Sun is below the horizon. Eclipses by other bodies are not modelled, and output does not depend on distance from the Sun.
Source: `Resources/ShadowCalculator.cs` (`IsInShadow`: the body's cylindrical shadow; `orbitingSun` → lit); `Components/VirtualVessel.cs` `UpdateShadowState`, `UpdateSolarDeviceDemand`; `Resources/SolarOptimizer.cs` (no distance term). Port: `resources.rs` `sunlight`, `Daylight` (a periodic sunset and sunrise schedule on rails; the horizon on the ground); test `the_fuel_cell_carries_the_battery_through_the_night_on_its_controller`. Eclipses by other bodies: DEC-84.

**POW-11 · Inherited · Ported.** How much a vessel's panels give depends on how they face each other, not on where the vessel is actually pointing. The old design assumed the vessel is held at the best attitude for its own panel layout: a fixed panel gives its rating times the cosine of the sun's angle to its face; a tracking panel turns about its axis and gives its rating times the sine of the sun's angle to that axis; the vessel's output is the best total over every direction the sun could be in (200 directions sampled), and each panel is shown its share in proportion to its rating. One panel alone gives its full rating.
Source: `SolarOptimizer.cs` `ComputeOptimalRate`; `VirtualVessel.cs` `ComputeSolarRates`, `DistributeSolarPanelCurrentRates`; `NovaSolarModule.cs` `ExtractPanelDirection` (the panel's face, or its pivot axis for a tracking panel, in the vessel's axes). Port: `world.rs` `solar_fraction` is the old computation (200 directions on the same Fibonacci spiral, cosine and sine as above), over the panels that are making power, each panel's face or axis turned into the vessel's axes by its rest pose (`Placement.org_rot`); every panel's demand is that fraction, bound to the sunlight condition (`resources.rs` `sync_demands`). The face or axis is KSP's: the client measures it on the model (the face of a fixed panel's `sun_transform`, the up axis of a tracking panel's `sunPivot`, which is what the old `NovaSolarModule` read: its `pivotName` default, set by no part) and reports it once after the install (`ReportPartGeometry`; client `Install.cs`). One panel alone gives its rating to the spacing of the sampled directions (the old optimiser's own resolution: over 99 % for a fixed panel). Without KSP's word on every panel: POW-40. Tests: `power_tests.rs` `pow11_a_layout_gives_what_the_best_attitude_for_it_gives_and_one_panel_its_rating` (four OX-STATs round a stack give between 120 and 128 W of 360). The available output is on the topic (`PowerDevice.available_power`). Open, as to whether the layout rule is wanted: DEC-98.

**POW-12 · Inherited · Ported.** A deployable panel (all but the OX-STAT) is shown extended in the editor and starts a fresh flight folded. It makes power only once fully extended. In flight the player extends it, and retracts it if it is retractable; each takes the length of its animation, and a retracting panel goes on making power until it is folded. The player acts on one panel at a time, or on all the vessel's panels at once (POW-27).
Source: `Nova/Components/NovaDeployableSolarModule.cs` (`OnStart`: editor extended, fresh launch retracted, a save's state restored; whether a panel left extended in the editor reached the pad extended through the state the craft file carries was not settled from the code; `Extend`, `Retract`: refused in flight for a non-retractable panel; `FixedUpdate`: `IsDeployed` flips when the animation ends); `VirtualVessel.cs` `ComputeSolarRates` (a panel that is not deployed gives nothing); `Nova/Telemetry/NovaPartTopic.cs` op `setSolarDeployed` (per panel, symmetry counterparts not included). Port: the server holds each panel's position as a ramp from 0 (folded) to 1 (extended) (`world.rs` `Deploy`), folded at launch, saved (`SolarPanelState.position`); it moves at one length of the animation per whole move, as KSP reports the length (`ReportPartGeometry.deploy_seconds`), and the end of a move is an event of the simulation (`resources.rs` `next_local_change`, `settle_deploys`). A panel makes power while extended and while folding (`Deploy::generating`). The player extends and retracts from the power view (POW-27; `SetSolarDeployed`); retracting a panel that is not retractable is refused, and a panel that is moving is left alone, as the old module ignored it. The client poses the part's animation from the server's ramp (`PartOutput.deploy`; client `NovaPartModule.cs`) and, in the editor, shows it extended; the module holds no state. Whether a panel left extended in the editor launches extended stays unsettled, as in the old code: every launch starts folded. Tests: `power_tests.rs` `pow12_a_panel_starts_folded_makes_power_only_once_extended_and_until_it_has_folded`; `tests/power.rs` `panels_unfold_and_fold_on_the_uis_command_and_a_test_load_switches_pow12_pow21_pow27`; in the game `nova-editor-power` (`crates/ksp-harness/src/nova_editor.rs`: built in the editor, launched folded, extended and retracted from the UI's channel, KSP's animation half out at half the time and held by the server's ramp; the SP-W 3x2's animation is 7.67 s). Without KSP's word on the animation: POW-42.

**POW-13 · Inherited · Ported.** The PB-NUK RTG gives 125 W when new and decays with plutonium-238's half-life of 32 032 days (87.7 years), in steps of 0.1 % of its output, one about every 46.2 days. Its age counts from the first moment it flies, and is saved.
Source: `Components/Electrical/Rtg.cs` (`StepDropFraction`, `StepDurationSeconds`, `DecayFactor`; `ReferenceUT` pinned in flight and saved); old data `electrical/RTG.cfg`. Port: `catalog.rs` `rtg_decay` (the old staircase: 0.999 to the power of the steps since launch, a step every `half_life × log2(1/0.999)` = 46.2 days); the generator's demand is that factor, changed at each step boundary, which bounds an advance like the end of a sunlight window, so whole orbits are still skipped between steps (`resources.rs` `next_local_change`). The age is `Part::rtg_since`, set at launch and saved (`RtgState.reference_ut`). The power topic serves what it gives now, its output when new and the loss expected over the next Kerbin year (`PowerDeviceKind::Rtg`, `RtgDecay`). Test: `power_tests.rs` `pow13_an_rtg_decays_in_steps_of_a_thousandth_and_a_year_skipped_equals_event_by_event` (a Kerbin year in low orbit, 4 445 orbits skipped, equal to event by event within 1e-6 of capacity). Its 1875 W of waste heat belongs to the thermal model, which has no spec yet.

**POW-14 · Inherited · Ported.** Fuel cells burn liquid hydrogen and liquid oxygen from the tanks their stage can draw from (STAGE-17):

| Part | Power, W | Liquid hydrogen at full power, L/s | Liquid oxygen at full power, L/s |
|---|---:|---:|---:|
| Fuel Cell (`FuelCell`) | 2500 | 0.000496 | 0.000231 |
| Fuel Cell Array (`FuelCellArray`) | 12000 | 0.002381 | 0.001111 |

Source: old data `electrical/FuelCell.cfg`, `FuelCellArray.cfg` (`ecOutput`, `lh2Rate`, `loxRate`; "Apollo-class single-stack PEM fuel cell … ~50 W/kg"); `Components/Electrical/FuelCell.cs`. Port: `data/Parts` `[fuel_cell]`; `resources.rs` (a producer with the reactants as inputs on its stage's nodes); test `the_fuel_cell_carries_the_battery_through_the_night_on_its_controller`.

**POW-15 · Designed · Ported.** A fuel cell runs by itself. It starts when the vessel's total battery charge falls below 20 % and stops when it rises above 80 %. On a vessel with no battery it runs all the time. The player has no switch. The thresholds are gameplay in their own right. Their purpose: a fuel cell is not used through an ordinary night. While the panels give nothing the batteries take up the slack until the sun comes back, and the cell starts only when the load is too great for them to last.
Source: owner, 2026-12-13 (DEC-120); before that Inherited from `FuelCell.cs` `OnPreSolve` (`SocOnThreshold`, `SocOffThreshold`: the sum over every battery; "no batteries" → always on); `NovaFuelCellModule.cs` ("The fuel cell is autonomous"). Port: watches on the total of the vessel's batteries (`Sim::watch_total`, `docs/solver-spec.md` §9 question 16; `resources.rs` `sync_watches`); with no battery the cell's demand is 1 (`sync_demands`). A controller that is new (a structure change, a load) is first set as the old code set it on every solve: on below 20 %, off above 80 %. The thresholds are data (`start_below`, `stop_above`). The total is not set at the crossing, so the instant is exact and the level is off by at most its rate times a nanosecond. Tests: `power_tests.rs` `pow15_a_fuel_cell_starts_below_a_fifth_of_the_total_charge_and_stops_above_four_fifths` (three batteries never at one fraction), `pow15_a_battery_that_lasts_the_night_never_starts_the_cell_and_one_that_does_not_cycles_it_at_a_fifth_and_four_fifths` (500 orbits with cycle skipping and no reactant burned; with a load the batteries cannot carry, the cell cycles at the thresholds), `tests/power.rs` `a_battery_and_its_fuel_cell_on_the_power_topic`; in the game `nova-editor-power` (an OKTO's test load under warp: on at 0.2000 of the total, off at 0.8000); the solver's `a_controller_on_the_total_of_two_batteries_switches_on_the_sum_and_sets_nothing` and `a_controller_on_a_total_inside_the_pattern_skips_and_equals_event_by_event`. Not built, and not to be: thresholds the player sets, or a switch (DEC-120).

**POW-16 · Inherited · Ported.** A fuel cell holds a small store of reactants of its own, launched full: 1.466 L for the single cell, 5.864 L for the array. It runs from that store and refills it from the tanks at 0.1466 L/s (array 0.5864 L/s) whenever it falls to 10 %, until full. So a cell keeps running for about half an hour after its tanks run dry (33 min for the single cell, 28 min for the array).
Source: `FuelCell.cs` (`Manifold`); `Components/Accumulator.cs` (`RefillOnFraction` 0.10, `RefillOffFraction` 1.00); `ComponentFactory.cs` `CreateFuelCell` ("ships with manifold primed"); old data (`manifoldCapacity`, `refillRate`). Port: the manifold is a store of its own (litres of the mix), launched full and saved (`FuelCellState.manifold`); the cell burns from it at the sum of its reactant rates; a load in the low class (POW-18) refills it from the tanks of the cell's stage at the refill rate, the reactants in the cell's proportions, switched on by a watch at a tenth and off by one at full (`resources.rs` `Layout::build`, `sync_watches`). The topic serves its level and whether it is refilling (`PowerDevice.manifold`). Test: `power_tests.rs` `pow16_a_fuel_cell_runs_on_its_manifold_after_its_tanks_are_dry_and_refills_from_a_tenth_to_full`. (The array's own comment says "same ~33 min runtime"; its numbers give 28 min.)

**POW-17 · Inherited · Withdrawn (DEC-121).** ~~When there is more generation than is used, the old design turned every generator down by the same fraction: solar panels, RTGs and running fuel cells alike.~~ Replaced by POW-41: it was the old solver's want of prioritised sources, not a design.
Source: `ProcessFlowSystem.cs` (generators are devices of the default class `Low`, shared out by `IterateDeviceAlpha` with equal satisfaction); `VirtualVessel.cs` `BuildSolarDevice`, `Rtg.cs`, `FuelCell.cs` (no class given). Withdrawn by the owner, 2026-12-13 (DEC-121).

**POW-41 · Designed · Ported.** Sources are used in order. When more power is available than is wanted, a fuel cell is turned down before solar panels and RTGs, including while the cell is switched on: if the sun returns while it runs, the panels carry what they can and the cell is turned down by as much.
Source: owner, 2026-12-13 (DEC-121). Port: what the solver does today (`docs/solver-spec.md` R1 to R5; `resources.rs` `GENERATOR_RANK`, `FUEL_CELL_RANK`), precisely:
- Loads are served first, by class (POW-18). Producers then run as hard as their output can be taken, in curtail rank: solar panels and RTGs (rank 0) first, fuel cells (rank 1) after them. Within a rank every producer is turned down by the same fraction of what it is asked for (a solar panel is asked for its layout's share in sunlight, POW-11; an RTG for its decayed output, POW-13).
- "Taken" means by a load or by a battery charging. A battery charges at most at its rate (POW-4), the battery staging drops last first (STAGE-25). So a switched-on fuel cell gives the loads' demand plus what the batteries can take, less what panels and RTGs give: with the sun back, the cell is turned down by the panels' output. It reaches nothing only when panels and RTGs alone cover the loads and every battery's charge rate (or the batteries are full). It does not charge batteries in preference to the panels.
- Batteries are drawn on last: never while a producer could still give more (R3, R4), so no battery discharges while a switched-on cell has output to spare; a battery discharges only for what the producers cannot give at their limits, the cell's included. A battery is never charged from another (R4).
- The switch itself is POW-15's, on the batteries' total, and is not affected by any of this.
Tests: `power_tests.rs` `pow41_a_running_fuel_cell_is_turned_down_before_solar_and_no_battery_is_drawn_while_it_runs` (in shadow the cell gives the 1005 W of loads and 350 W of charge; in sunlight 90 W less, and the panel is never curtailed); `resources.rs` `at_rest_only_boil_off_moves_and_the_generator_covers_the_avionics`.

**POW-40 · Provisional · Ported.** Until KSP has said which way every panel of a vessel faces (a server running without KSP, as in tests and `just server-dev`), the layout is not known and every panel gives its full rating in sunlight, as before POW-11 was ported.
Source: `world.rs` `solar_fraction`. Open: DEC-123.

**POW-42 · Provisional · Ported.** A panel whose animation KSP has not described unfolds and folds at once. (The old module did the same for a model with no animation.)
Source: `core.rs` `op_set_solar_deployed` (`deploy.seconds` unset is zero); old `NovaDeployableSolarModule.cs` `Extend` (`anim == null`). Open: DEC-123.

## 4. Consumers and who is served first

**POW-18 · Inherited · Not ported.** When the bus cannot supply every consumer, consumers are served by class, a higher class first; a lower class gets only what the higher ones leave. Within a class a shortage is shared so that every consumer gets the same fraction of what it asks. There were three classes, fixed per kind of device:

| Old class | Electrical consumers in it | Served now |
|---|---|---|
| Critical | radiator pumps (POW-24) | not simulated |
| High | avionics of pods and cores (POW-19); cryocoolers (TANK-15); landing-leg motors (POW-24) | avionics and cryocoolers, sharing a shortage; leg motors not simulated |
| Low (the default) | reaction-wheel recharging (POW-22); lights (POW-23); ion engines (ENG-18); the thermometer (POW-24); the test load (POW-21) | lights, the test load, and the refilling of a fuel cell's manifold (POW-16, a default-class device in the old code); wheels, ion engines and the thermometer not simulated |

Source: `ProcessFlowSystem.cs` (`Priority { Critical, High, Low }`, `IterateDeviceAlpha`: "for each priority P in [Critical, High, Low]", max-min fair within each); `VesselSystems.cs` `AddDevice` (default `Priority.Low`); `Control/Command.cs`, `Control/Probe.cs`, `Propulsion/TankVolume.cs`, `Structural/LandingLeg.cs` (`Priority.High`); `Thermal/Radiator.cs` (`Priority.Critical`); `Propulsion/IonEngine.cs` (its power `Priority.Low`). Port: the rule is the solver's (`docs/solver-spec.md` R1, R2; `resources.rs` `CLASS_HIGH`, `CLASS_LOW`). Ported for every consumer the server simulates; the Critical class, leg motors, wheels, ion engines and the thermometer are not (POW-22 to POW-24 say what they wait on), hence Not ported. Between High and Low sits a class for engines (`CLASS_ENGINE`), which draw propellant and no power: it meets the power classes only where a fuel cell's manifold refill (Low) and an engine draw on the same tanks, and then the engine is served first, as in the old design, where engines were outside the power problem. Test: `power_tests.rs` `pow18_a_shortage_is_served_by_class_and_shared_by_satisfaction_within_one`. The number of classes, and whether they are fixed per kind or set by the player, is DEC-65; fairness within a class is DEC-79.

**POW-19 · Inherited · Ported.** Every pod, cockpit and probe core draws power for its avionics all the time, in flight and on the pad: from 2 W (QBE, RC-XS1) to 150 W (Mk1-3). The values are in POW-5's table, and also: OKTO2 5 W.
Source: `Control/Command.cs`, `Control/Probe.cs` (`IdleDraw`, demand 1, `Priority.High`); old data (`idleDraw`); commit `582d622` ("Dragon-class baseline ≈ 75 W; cubesats 1–3 W; crewed pods 50–150 W"). The comment at the head of `Command.cs` calls this "a single Low-priority device"; the code and commit `e5c01c8` put it in `High`. Port: `data/Parts` `[load] power_w` (every value matches); `resources.rs` (`ProcessKey::Avionics`, class 0).

**POW-20 · Inherited · Ported.** Running out of power takes nothing away from the player: a vessel with a pod or probe core can be flown however flat its batteries. Starved avionics only show a lower draw.
Source: `NovaCommandModule.cs`, `NovaProbeModule.cs` (the part is a full control source unconditionally); nothing reads the avionics' delivered power but the power view (`Telemetry/PartFormatter.cs`). The comments disagree with the code: `Command.cs` and `Probe.cs` say a starved flight computer "loses control authority", and commit `e5c01c8` "eventually the vessel loses authority without it"; no code does it. Port: a vessel is controllable when it has a command part (`world.rs` `Vessel::controllable`), whatever its charge. Whether starved avionics should cost control is DEC-99.

**POW-21 · Inherited · Ported.** Every pod and probe core has a 1000 W test load the player can switch on in flight, part by part, to drain the bus. It is off at every launch, load and quickload, is never saved, is served in the low class, and is not counted in the editor's budget.
Source: `Command.cs`, `Probe.cs` (`TestLoadRate`, `TestLoadActive`: "Doesn't persist across save/load"); `NovaPartTopic.cs` op `setCommandTestLoad` (flight only); old UI `power/PowerView.svelte` (the LOAD button); old data (`testLoadRate = 1000` on all 29 command parts). Port: a load of the low class, off unless the player switches it on with `SetTestLoad` (flight only; `core.rs` `op_set_test_load`), never saved (`Part::test_load`, off after every load), shown as its own kind on the power topic (`PowerDeviceKind::TestLoad`). It is not in the editor's budget (POW-28). Tests: `power_tests.rs` `pow21_pow23_a_test_load_is_off_at_launch_and_after_a_load_and_a_light_draws_from_launch`; `tests/power.rs` `panels_unfold_…_pow21_pow27`. Whether it is a player feature at all: DEC-102.

**POW-22 · Inherited · Not ported.** A reaction wheel draws its rated power for each axis at full torque, so up to three times its rating with all three axes at full. Each wheel has its own energy store of 10 s at its rating, launched full, which it runs from; it recharges from the bus at its rating, starting when the store falls to 10 % and stopping when full. Recharging is in the low class. A wheel loses torque only when its store is empty and the bus cannot keep up, in proportion to what it gets. Ratings are 50 W per kN·m of torque, averaged over the axes:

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
| ReStock Plus: RC-XS1, RC-M001, RC-XL001 | 0.25, 1, 30 | old 25, 100, 600; now 12.5, 50, 1500 |

Source: `Propulsion/ReactionWheel.cs` (`BufferCapacityJoules` = 10 × `ElectricRate`, `RefillRateWatts`, `Satisfaction`, `PushTapRate`); `Accumulator.cs` (10 % and 100 %); `NovaVesselModule.cs` (torque × `Satisfaction`); old data `electricRate`; commit `7668c43` (the 50 W per kN·m anchor). Port: the wheel is inert (`defs.rs` `INERT_COMPONENTS`): it draws nothing and gives no torque. Its electrical side waits on command and control (no spec yet, `decisions.md` §5): what drains a wheel's store is the torque attitude control asks of it, and nothing asks yet (the client owns SAS, DEC-18, and reports no torque). A store and a refill with nothing drawing on them would show a full store and no draw, which is not the rule. The definitions carry the ratings; the three ReStock Plus drone cores' were "corrected" to 50 W per kN·m (`docs/stock-parts.md` §10.1), although commit `dcfa3bf`, which wrote them, says it used stock's own rate × 1000 instead: DEC-101.

**POW-23 · Inherited · Ported.** The Illuminator Mk1 spotlight draws 50 W, all the time, from launch. The player has no switch, and in the old mod it gave no light: stock's light module is removed and Nova's does nothing.
Source: `Components/Electrical/Light.cs` (demand always 1); `Nova/Components/NovaLightModule.cs` (empty); old data `electrical/spotLightMk1.cfg` (`!MODULE[ModuleLight]`, `rate = 50`); commit `83e8a03` ("50 W per spotlight"). Port: a constant 50 W load of the low class from launch, with no switch, shown as its own kind (`PowerDeviceKind::Light`); it gives no light, as before. Test: `power_tests.rs` `pow21_pow23_…`. Whether lights are designed at all: DEC-100.

**POW-24 · Inherited · Not ported.** Other consumers, and what a shortage does to each:

| Device | Draw | Class | Short of power |
|---|---|---|---|
| Landing legs (LT-1, LT-2, LT-05) | 30, 80, 200 W while moving, nothing at rest | High | the leg moves slower, and stops where it is with no power |
| Radiator pumps (folding radiators) | 2.5 × 10⁻⁶ W per W of cooling: at most 0.0175, 0.0875 and 0.175 W for the three sizes; fixed panels none | Critical | cooling falls with it |
| Thermometer | 10 W while it is observing | Low | nothing: the observation goes on |
| Ion engine | ENG-18 | Low | thrust falls (ENG-18) |
| Avionics | POW-19 | High | nothing (POW-20) |
| Cryocoolers | TANK-13 | High | boil-off rises toward the passive figure (TANK-14) |
| Lights | POW-23 | Low | nothing visible |

Source: `Structural/LandingLeg.cs` (`MotorPowerW`, demand while moving), `Nova/Components/NovaLandingLegModule.cs` (step × `leg.Activity`: "a starved bus freezes the leg in place"); `Thermal/Radiator.cs` (`EcPerWattCooling`); `Science/Thermometer.cs` (demand while active; its satisfaction is read by nothing); old data `structural/LandingLegs.cfg`, `thermal/Radiators.cfg`, `science/sensorThermometer.cfg`. Port: legs, radiators and the thermometer are inert (`defs.rs` `INERT_COMPONENTS`). Each waits on another system: a leg draws only while it moves, and moving is the landing legs' (deploy state, the motor's position, physics; with docking ports and legs in `decisions.md` §5); a radiator pump's draw is per watt of heat it rejects, which is the thermal model's (no spec yet); the thermometer draws while it observes, which is science's. The ion engine is ENG-18, which waits on the thermal model for its trip. None is built here, and no thermal model is invented.

**POW-25 · Inherited · Ported.** Antennas draw no power: their transmit power is a figure in the link budget, not a load on the bus.
Source: `Components/Communications/Antenna.cs` (no electrical input; `TxPower` used by the link model). Port: antennas are inert; nothing draws for them. (Engines generate none either: ENG-25.)

## 5. What the player sees and does in flight

**POW-26 · Inherited · Differs.** The power section has three groups, each with its total:
- *Generation*: solar panels, gathered into a group with its total and its rating now when there is more than one; each panel with what it gives now over what it could give now (zero in shadow or folded); each RTG with its output, a gauge of what is left of its output when new, and the loss expected over the next Kerbin year; each fuel cell with its output over its rating, whether it is running or standing by, and a gauge of its reactant store, lit while refilling.
- *Consumption*: a row for every device: each pod's or core's avionics with its test-load switch, and for the OKTO2 its stored-commands gauge; each reaction wheel, opening to its torque and its energy store; lights; ion engines, with the reason when tripped; radiator pumps; cryocoolers, with their stage control, heat and boil-off; and all landing legs as one row ("Landing Legs (4)") with how many are moving.
- *Storage*: a gauge of the vessel's total charge, stored over capacity and the net rate; then each battery with its gauge, charge and rate.

Rates are shown without a sign: colour says whether power is coming or going. Pointing at a row lights up its part in the scene.
Source: old UI `power/PowerView.svelte`; `Nova.Core/Telemetry/PartFormatter.cs` (frames `S`, `B`, `W`, `L`, `F`, `C`, `P`, `R`, `X`). Port: the vessel view's Power section (new UI `vessel/adapters/server-build.ts`, `vessel/build.ts` `powerSubsystem`): a headline of the net flow in watts and the charge as a percentage; a charge row opening to each battery; *Supply* grouped as Solar arrays, RTGs and Fuel cells, and *Demand* as Cryocoolers and Loads, each with what it gives or takes now and its rating where it falls short ("of 60 W"), "no sun", or "starts below 20 %" for a fuel cell standing by. Different: the server now serves what the old rows showed for every device it simulates (protocol 10): avionics, the test load and lights as kinds of their own (`PowerDeviceKind` `LOAD`, `TEST_LOAD`, `LIGHT`), each panel's output over what it could give now (`available_power`) and how far it is unfolded (`deploy`), each RTG's output now, when new and its expected loss over a Kerbin year (`RTG`, `rtg`), each fuel cell's store and whether it is refilling (`manifold`), each battery's gauge and the total's (POW-8). The new UI shows them in the existing rows; the finer layout (panels gathered with a total, the RTG's gauge, the landing-leg row) is the UI's to design (DEC-92). No wheel, ion, radiator or leg rows: those devices are not simulated (POW-22 to POW-24).

**POW-27 · Inherited · Ported.** In flight the player can extend or retract each deployable solar panel (POW-12) from its row, and from the solar group extend every folded panel, or retract every extended panel that can be retracted. A panel that is moving shows so until the move ends. The player can also switch each test load (POW-21) and set each cryocooler's stage (TANK-53).
Source: old UI `power/PowerView.svelte` (`setSolarDeployed`, `bulkSetSolarDeployed`: Extend all, Retract all; `setCommandTestLoad`; `cycleCoolerRow`). Port: the cooler stage (TANK-53); panels by `SetSolarDeployed` (one panel or several; retracting one that cannot be retracted refuses the whole command, and a moving panel is left alone) and the test load by `SetTestLoad` (`core.rs`); the new UI has Extend and Retract on each panel's row, Extend all and Retract all on the solar group, and a switch on each test load (`vessel/adapters/server-build.ts`). Test: `tests/power.rs` `panels_unfold_and_fold_on_the_uis_command_and_a_test_load_switches_pow12_pow21_pow27`.

## 6. In the editor

**POW-28 · Inherited · Ported.** The editor shows the craft's power budget from rated figures: generation (each panel's rating, each fuel cell's rating, each RTG's power when new) against consumption (avionics, each wheel's recharge rating, lights, ion engines at full, cryocoolers at their highest stage, radiator pumps at full, landing-leg motors at full; test loads not counted), and storage as each battery's capacity and their total. Panels are counted at their full rating whatever their orientation.
Source: old UI `power/PowerView.svelte` (`mode = 'editor'`: `generationRate`, `consumptionRate`, the storage rows); old UI `editor/EditorVesselPanel.svelte` (the Power section). Port: the server works out each part's rated figures from its definition and loadout (`preview.rs` `rated`; the wheel's, ion engine's, radiator pump's and leg motor's from their declared, not yet simulated, components; a pump at its larger cooling, as POW-24's table) and the sums, and serves them on the craft document (`CraftPart.rated_power`, `battery_capacity`, `EditorCraft.power_budget`), recomputed when the document changes. The editor's vessel view shows them in its power section in design mode: generation against consumption, each part's row with what it is, and the batteries' capacity (`vessel/adapters/editor-build.ts` `designPower`). Tests: `tests/editor.rs` `pow28_the_editor_budget_is_every_parts_rated_figures_and_it_is_on_the_frame`; new UI `adapters.test.ts` "the editor shows the server's previews".

## 7. Noted, not rules

- **Units on the way in.** The old data's stock values were rescaled to joules and watts in `83e8a03` (batteries at 720 kJ/kg, then quartered in `582d622` to 180 kJ/kg; solar at 290 W/m²; lights 50 W) and `7668c43` (wheels). Old saves written before those commits are not a concern (no compatibility: `CLAUDE.md`).
- **The OKTO2** is the only part with the probe model (`NovaProbeModule`: a SAS level and a store of commands from the ground) and has no battery (`docs/stock-parts.md` §10.2 item 4; DEC-68). Its store of commands is command and control, not power (ENG-12).
- **Stock's electricity on two parts.** The two fuel cells keep stock's ElectricCharge buffer in the old data (50 and 300 units); under the new client every stock resource is stripped, so they hold none (`docs/stock-parts.md` §10.2).
