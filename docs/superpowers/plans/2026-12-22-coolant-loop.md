# Coolant Loop Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ammonia coolant as a vessel-wide heat buffer, an evaporator that spends it, radiators whose mounting and surroundings matter, and fuel cells that make heat.

**Architecture:** The heat bus in `resources.rs` is turned round to carry *cold*: heat sources consume it, radiators and evaporators are producers of it ranked after fuel cells, and coolant is one store of it. The evaporator also consumes ammonia from the tanks; the coolant store's capacity follows in 1 % steps. Panels and radiators are rated at one common attitude, in sunlight that falls with distance.

**Tech Stack:** Rust (`server/`), protobuf, C# (`plugins/Nova.Client`), Svelte/TypeScript (`ui/`), TOML definitions (`data/`).

**Spec:** `docs/superpowers/specs/2026-12-22-coolant-loop-design.md`. Read it whole, with `specs/design/thermal.md` and `specs/design/power.md` §2–§3.

## Global Constraints

- Work in a worktree: `.worktrees/coolant-loop`, branch `coolant-loop`.
- The solver's core (`server/nova-solver/src`) does not change.
- Results are the same bytes on any number of workers, and in replay. No wall clock, no IO in the core; nothing a peer sends may panic it.
- No damage or wear. No link with aerodynamic heating. Coolant is never required for a radiator to work.
- Ammonia: 0.6 kg/L, 4700 J/kg·K, 40 K swing, 1.2 MJ/kg to evaporate. Per litre: 112 800 J held, 720 000 J evaporated. Always computed from the definition, never written as literals in code.
- Evaporator: 25 000 W, 25 kg, no power, launches off, never switches itself on.
- Sunlight on a fixed radiator: absorptivity 0.10, emissivity 0.9, 290 K, 1361 W/m² at S = 1.
- Steps: S 1 %; ambient pressure 0.05 atm; evaporated coolant 1 % of the vessel's ammonia tank capacity.
- Specs state intent only (no status or history). Every player-visible change updates its spec in the same commit. Tests cite rule ids and state invariants; no change-detector tests.
- No migration code. Bump `PROTOCOL_VERSION_CURRENT` in a `.proto` whose messages change (topics is 35, control 45).
- Commit messages end with `via [HAPI](https://hapi.run)`, `Co-Authored-By: HAPI <noreply@hapi.run>` and the Claude attribution line.

## Review Focus

- A craft with an evaporator on and its ammonia run dry: the evaporator gives nothing, the loop has no buffer, nothing divides by zero (Task 5).
- A craft launched with an empty or part-filled ammonia tank: capacity follows litres held, not tank size (Task 4).
- Staging away the only ammonia tank while the loop is warm: the remaining vessel has no buffer and goes on (Task 4).
- Saving and loading in the middle of an evaporation step gives the same run as not saving (Task 5).
- High warp on an eccentric solar orbit, S changing continuously: bounded events, and the same result as short advances (Task 2).

## File map

| File | Responsibility here |
|---|---|
| `server/nova-solver/tests/cold.rs` (new) | The cold bus arrangement on the solver alone |
| `server/nova-server/src/thermal.rs` (new) | Pure rules: attitude shared by panels and radiators, sunlight on radiators, rating by pressure, coolant arithmetic |
| `server/nova-server/src/resources.rs` | The bus turned round, coolant store, evaporator, steps |
| `server/nova-server/src/world.rs`, `save.rs`, `proto/nova.proto` | Coolant and evaporator state, split, persistence |
| `server/nova-server/src/{defs,catalog}.rs`, `data/`, fixtures | Definition keys and figures |
| `server/nova-server/src/{topics,core,preview}.rs`, `proto/nova_topics.proto` | What is served, the switch, the editor's budget |
| `ui/apps/nova/src/components/thermal/` | Flight and editor views |
| `plugins/Nova.Client/Install.cs`, `parts/NovaEvaporator/` | Radiator animation length, the new part |

---

### Task 1: The heat bus carries cold

Behaviour is unchanged except that coolers yield to avionics (POW-18).

**Files:** Create `server/nova-solver/tests/cold.rs`. Modify `server/nova-server/src/resources.rs`, `server/nova-server/src/catalog.rs` (`HEAT` stays for the RTG's own mass; add `pub const COLD: &str = "Cold"`), `specs/design/thermal.md` (THERM-1, THERM-5), `specs/solver-spec.md` (a note beside §3.3 point 7), `specs/topic-protocol.md` (the paragraph saying coolers and avionics are one class).

**Interfaces produced:** in `resources.rs`, `const RADIATOR_RANK: i32 = 2; const EVAPORATOR_RANK: i32 = 3;` (after `FUEL_CELL_RANK = 1`); `CLASS_RADIATOR` is deleted; the node variable `cold_bus`.

- [ ] **Step 1:** Write `cold.rs` with `common::solve_checked`. Problem: H2 store; battery (max rate 500 W); coolant store on the cold bus; load class 0; cooler class 1 (50 W, 500 W of cold); solar producer 0 (1000 W); cell producer 1 (2500 W, 1667 W of cold); radiator producer 2 (pump 0.01 W/W); evaporator producer 3 (25 000 W). Cases, each with full battery unless said:

```rust
// sun_covers_the_load: load 500, coolant full, evaporator on
cell == 0.0; solar == 0.5; radiator == 0.0; evaporator == 0.0
// warm_coolant_never_runs_the_cell: coolant half, radiator 5000, evaporator on
cell == 0.0; solar == 0.55; radiator == 1.0; evaporator == 1.0
// in_the_dark_the_cell_runs_for_its_loads_only: no sun
radiator * 5000.0 == cell * 1667.0; cell in 0.2..0.203; evaporator == 0.0
// avionics_before_coolers: no sun, no battery, load 100, radiator 100 (no pump), coolant empty, evaporator off
load == 1.0; radiator == 1.0; cooler == (100.0 - 66.68) / (500.0 + 50.0 * 0.6668)
// coolant_takes_the_excess: no sun, no battery, load 2000, radiator 100 (no pump), coolant full
load == 1.0; net_charge(coolant) == -(0.8 * 1667.0 - 100.0)
```

- [ ] **Step 2:** `cargo test -p nova-solver --test cold`. Expected: PASS at once (it states what the solver already does). If one fails, stop and report: the design rests on it.
- [ ] **Step 3:** In `resources.rs` tests add `pow_18_avionics_keep_their_power_before_a_cooler_keeps_its_cold` (a craft short of power: avionics activity 1.0, cooler below 1.0). Run it; expected FAIL (they share today).
- [ ] **Step 4:** Turn the bus round in `Layout::build`: cooler `input(cold_bus, cooler.heat)` in `CLASS_SECOND` (the boil-off loads stay `CLASS_HIGH`); RTG outlet `input(node, w).input(cold_bus, w)`; radiator `Process::producer(RADIATOR_RANK).output(cold_bus, vacuum_w)` with its pump input. Correct the module note that says there is no thermal model.
- [ ] **Step 5:** `cargo test -p nova-solver && cargo test -p nova-server`. Expected: PASS, with the existing `therm_*` and `tank_14_*` tests unchanged. A test that asserted the old equal sharing between coolers and avionics is updated to POW-18.
- [ ] **Step 6:** Update the specs named above; commit `refactor(thermal): the heat bus carries cold; coolers after avionics (POW-18)`.

### Task 2: Sunlight falls with distance (POW-10, #116)

**Files:** Modify `resources.rs` (`Sunlight`, `sunlight`, `sync_sun`), `world.rs` (`Vessel.sunlight: f64`), `topics.rs` (panel availability, near line 547), `specs/design/power.md` (POW-10: the step is 1 %). Test: `resources.rs`, `power_tests.rs`.

**Interfaces produced:**
- `pub fn sun_strength(bodies: &Ephemeris, vessel: &Vessel, ut: f64) -> f64`: (Kerbin's semi-major axis ÷ distance)², the distance being the vessel's own when it orbits the Sun, else that of the planet whose system it is in.
- `pub fn sun_strength_until(bodies: &Ephemeris, vessel: &Vessel, from: f64) -> f64`: the UT at which it will have moved 1 % from its value at `from`, or infinity.
- `Vessel.sunlight`: S as handed over; derived, never saved. The `sun` condition's lit value becomes S (0.0 in shadow), so `sunlit` stays `condition > 0`.

- [ ] **Step 1:** Failing tests:

```rust
// pow_10_a_panel_gives_the_inverse_square_of_its_distance
orbiting the Sun at 2x Kerbin's distance: output == 0.25 * its output at 1x (1e-2 relative)
orbiting the Sun at 0.5x: 4.0 times (1e-2 relative)
// pow_10_sunlight_is_handed_over_in_steps: over one eccentric solar orbit (e = 0.4),
//   |S held - S true| <= 1.01 % of S true at 1000 sampled instants
// a_long_span_equals_short_ones: the same orbit advanced in one call and in 500 ends with
//   equal battery levels (1e-6 relative) and fewer than 1000 events
```

- [ ] **Step 2:** Run; expected FAIL (panels ignore distance).
- [ ] **Step 3:** Implement. `Sunlight`'s `until`/`from` windows are cut at `sun_strength_until`. Search by sampling at 1/720 of the orbit then bisecting, as `sunlight` does for shadow.
- [ ] **Step 4:** `cargo test -p nova-server`. Expected PASS; a test expecting a rating in Kerbin's own orbit holds within Kerbin's zero eccentricity.
- [ ] **Step 5:** Update POW-10, commit `feat(power): sunlight falls with the square of distance (POW-10)`, body `Closes #116`.

### Task 3: Radiators: one attitude with the panels, air, and new figures

**Files:** Create `server/nova-server/src/thermal.rs`. Modify `world.rs` (`solar_fraction` moves into it; `Vessel.ambient_atm: f64`), `core.rs` (sets `ambient_atm` each tick from `aero::air`, rounded to 0.05 and capped at 1.0, marking the vessel `dirty` on a change), `resources.rs`, `topics.rs`, `defs.rs`, `catalog.rs`, `preview.rs`, the six radiator files in `data/Parts/Stock/`, fixture `radiator.toml`, `specs/design/thermal.md` (THERM-2), `specs/design/power.md` (POW-11).

**Interfaces produced:**

```rust
/// What sunlight costs a radiator, as a share of its vacuum rating.
pub enum Faces { One, Two, EdgeOn }              // flat panel, fin, folding
pub fn sun_loss(faces: Faces, normal: [f64; 3], sun: [f64; 3], s: f64) -> f64;  // 0..=1
pub struct Shares { pub solar: f64, pub radiators: BTreeMap<PartId, f64> }  // 1 - loss, in sunlight
pub fn layout(v: &Vessel, s: f64) -> Shares;     // POW-11's 200 directions, greatest product
pub fn rating_w(vacuum_w: f64, atm_w: f64, share: f64, ambient_atm: f64) -> f64;
```

`RadiatorDef.faces: Faces`; `RadiatorDef.normal: Option<[f64; 3]>`, from the part's reported `bounds`: the thinnest axis, for `One` signed away from the surface attach node. Definition key `faces = 1` or `2`, required on a fixed radiator and refused with `deploy_animation`.

- [ ] **Step 1:** Failing tests in `thermal.rs`:

```rust
sun_loss(One, x, x, 1.0) ≈ 0.377;  sun_loss(One, x, -x, 1.0) == 0.0;  sun_loss(One, x, x, 6.7) == 1.0
sun_loss(Two, x, -x, 1.0) ≈ 0.1885; sun_loss(EdgeOn, ..) == 0.0
rating_w(1500.0, 2100.0, 1.0, 0.5) == 1800.0;  rating_w(1000.0, 1000.0, 0.62, 1.0) == 1000.0
// pow_11_no_fixed_radiator_changes_nothing: layout(v, s).solar equals the old solar_fraction, bit for bit
//   (port its two tests in power_tests.rs), with and without a folding radiator, at s = 0.2, 1, 7
// same_face at s = 1: solar > 0.99, radiator ≈ 0.62 (0.01)
// same_face at s = 6.7: solar ≈ 0.20 (0.03), radiator ≈ 0.50 (0.05)
// right_angles at s = 6.7: both > 0.95
// no_panels: a lone fixed radiator keeps its full share
// a radiator with no reported bounds: share 1.0
```

- [ ] **Step 2:** Run; expected FAIL to compile, then implement `thermal.rs`.
- [ ] **Step 3:** Failing tests in `resources.rs`: a fixed radiator facing with its panel rejects its reduced rating in sunlight and its full one in shadow; `therm_2_pressure` (at `ambient_atm = 1.0` a folding one rejects `atm_w`); `therm_4_an_rtg_in_kerbins_air_stays_below_its_limit`.
- [ ] **Step 4:** Wire it in. Demand is `rating_w / vacuum_w` (it may exceed 1). A fixed radiator is two producers of `RADIATOR_RANK`: `ProcessKey::Radiator` at its sunlit rating, and `ProcessKey::RadiatorShade`, the difference to its shaded rating, bound to a new `dark` condition scheduled with `sun` (1.0 in shadow). `devices.radiator` is the sum. RTG passive demand uses `rating_w(vacuum_rejection_w, atm_rejection_w, 1.0, ambient)`.
- [ ] **Step 5:** Set the figures (W vacuum / W at 1 atm / pump W per W): `radPanelSm` 200/200/0, `radPanelEdge` 600/600/0 with `faces = 2`, `radPanelLg` 1000/1000/0, `foldingRadSmall` 1500/2100/0.01, `foldingRadMed` 7500/10500/0.01, `foldingRadLarge` 30000/42000/0.01. The other fixed panels `faces = 1`. Correct the files' comments.
- [ ] **Step 6:** `preview.rs` looks for the radiator's pump in `def.inert`, where it no longer is, so the power budget omits it. Failing test `pow_28_a_radiators_pump_is_in_the_budget`: a craft with `foldingRadSmall` counts 21 W. Fix from `def.radiator`.
- [ ] **Step 7:** `cargo test --workspace`. Expected PASS. Update THERM-2 and POW-11; commit `feat(thermal): radiators by mounting, sunlight and air (THERM-2, POW-11)`, body `Closes #156`.

### Task 4: Ammonia and the coolant store

**Files:** Modify `data/Resources/Nova.toml` and the fixture resources, `defs.rs`, `catalog.rs`, `world.rs`, `resources.rs`, `save.rs`, `proto/nova.proto`, `thermal.rs`, `specs/design/thermal.md`, `specs/design/tanks.md`, `specs/part-data.md` §4.

**Interfaces produced:**

```toml
[[resource]]
name = "Ammonia"
abbreviation = "NH3"
density_kg_per_l = 0.6
coolant = { specific_heat_j_per_kg_k = 4700, swing_k = 40, evaporation_j_per_kg = 1200000 }
```

```rust
pub struct CoolantDef { pub held_j_per_l: f64, pub evaporation_j_per_l: f64 }  // ResourceDef.coolant: Option<CoolantDef>
/// The vessel's coolant. `cold` is joules of room for heat; warm share = 1 - cold / capacity_j.
pub struct Coolant { pub litres: f64, pub capacity_j: f64, pub cold: Level }   // Vessel.coolant: Option<Coolant>, None with no ammonia
pub fn warm_share(c: &Coolant, ut: f64) -> f64;
```

`litres` is what the capacity was last worked out from. `StoreKey::Coolant` is the store on the cold bus. All ammonia tanks sit on one vessel-wide node, one drain rank, apart from `Fluids`. Only one resource may declare `coolant`; a second refuses the game, naming file and line.

- [ ] **Step 1:** Failing tests in `resources.rs`, on a craft with a source making 1000 W beyond its radiators and 100 L of ammonia:

```rust
// therm_7_coolant_takes_the_excess_until_it_is_warm:
//   source at full until t = 100.0 * 112_800.0 / 1000.0 = 11_280 s (1e-6), then held to the radiators
// coolant_recools_at_the_spare_capacity: source off, warm share falls at (rating / capacity) and stops at 0
// a_load_below_the_rating_leaves_the_coolant_cold, and the sim has no event over 10 days from it
// capacity_follows_what_a_tank_holds: a 100 L tank launched with 40 L holds 40 * 112_800 J; launched empty: coolant is None
// no_ammonia_is_therm_1: the same results as Task 1's tests
// heat_is_conserved over 20 random crafts and runs: made - rejected == change in held (1e-6 relative)
```

In `world.rs`: `split_leaves_both_pieces_at_the_same_warm_share` (0.5 before; 0.5 and 0.5 after, litres by tank); `staging_away_the_only_coolant_leaves_none` (the vessel left has `coolant == None` and advances). In `save.rs`: a loaded world continues exactly as the saved one, with warm coolant.
- [ ] **Step 2:** Run; expected FAIL. Implement; the saved state is the `cold` accumulator and `litres` on the vessel's state. `World::split` gives each piece `litres` and `cold` in proportion to its ammonia.
- [ ] **Step 3:** `cargo test --workspace`; `cargo test -p nova-server --test threads --test journal`. Expected PASS.
- [ ] **Step 4:** Rewrite THERM-1 and add THERM-7 (coolant) from design §3–§4; state in `tanks.md` that ammonia is a fluid that does not boil off. Commit `feat(thermal): ammonia aboard is the loop's heat capacity (THERM-7)`.

### Task 5: The evaporator

**Files:** Modify `defs.rs`, `catalog.rs`, `world.rs` (`Part.evaporator_on: bool`), `save.rs`, `proto/nova.proto`, `resources.rs`, `core.rs`, `proto/nova_topics.proto`, `tools/scripted-client/src/topics.rs`. Create `data/Parts/Nova/NovaEvaporator.toml`, `parts/NovaEvaporator/NovaEvaporator.cfg`, a fixture `evaporator` part. Specs: `thermal.md` (THERM-8), `topic-protocol.md` §5.9.

**Interfaces produced:** definition `[evaporator] cooling_w = 25000`, group `power.heat`, `dry_mass_kg = 25`; `EvaporatorDef { cooling_w: f64 }`; `ProcessKey::Evaporator(PartId)`; `ProcessKey` share on `devices.evaporator: f64`; command `SetEvaporator { repeated uint32 parts = 1; bool on = 2; }`, answered as `SetRadiatorDeployed` is (`UNKNOWN_TARGET`: not an evaporator; already so: OK).

- [ ] **Step 1:** Failing tests in `resources.rs`:

```rust
// therm_8_evaporating_resets_the_coolant: 100 L fully warm, no source, no radiator, evaporator on:
//   ends cold with litres == 100.0 * 720.0 / 832.8 (0.5 %)
// it_spends_nothing_when_the_radiators_cope: coolant cold, source below the rating, 1 day: litres unchanged
// it_does_only_what_the_radiators_leave: rate of ammonia == (source - radiators) / 720_000 L/s
// the_warm_share_never_jumps: across every step |change| < 1e-9
// run_dry: source above the radiators, evaporator on, until no ammonia: coolant is None, source held to the
//   radiators, no fault, no NaN in any level
// heat_is_conserved with steps: made == rejected + evaporated + change held, where evaporated is
//   litres * 720_000 J plus the warmth of the litres taken off at each step
// saved_in_mid_step_continues_as_unsaved
// a_fuel_cell_does_not_run_for_an_evaporator
```

- [ ] **Step 2:** Run; expected FAIL. Implement: `Process::producer(EVAPORATOR_RANK).demand(on).input(ammonia_node, cooling_w / evaporation_j_per_l).output(cold_bus, cooling_w)`. `next_local_change` gives the time at which the ammonia held will be 1 % of the vessel's ammonia tank capacity below `coolant.litres`, or empty. At that time: new litres from the tanks, `capacity_j` and `cold` both multiplied by new ÷ old, and the simulation restructured with the coolant store taken from the mirror (`remap` `None` for it).
- [ ] **Step 3:** Failing test in `tests/topics.rs`: `SetEvaporator` on, refused for a part that is not one, and the state survives a quickload. Implement `op_set_evaporator` beside `op_set_radiator_deployed`; bump the topics protocol to 36.
- [ ] **Step 4:** Write the part files. The `.cfg` follows `parts/NovaPayloadAdapter/`, without `NovaShapeModule`, with a surface attach node, title "Coolant Evaporator", borrowing a small stock model; give it an explicit `DRAG_CUBE`. Add it to `client-install`'s parts if they are listed by name.
- [ ] **Step 5:** `cargo test --workspace`. Expected PASS. Write THERM-8; commit `feat(thermal): an evaporator spends ammonia to cool the loop (THERM-8)`.

### Task 6: Fuel cells make heat

**Files:** Modify `defs.rs`, `catalog.rs` (`FuelCellDef.waste_heat_w: f64`), `resources.rs`, `data/Parts/Stock/FuelCell.toml`, `FuelCellArray.toml`, the fixture fuel cell, `specs/design/power.md` (POW-14), `thermal.md` (THERM-5).

- [ ] **Step 1:** Failing tests: `pow_14_a_cell_gives_heat_in_proportion_to_its_output`; `a_cell_whose_heat_has_nowhere_to_go_is_turned_down` (no radiator, no coolant: output 0); `therm_5_short_of_cooling_avionics_outlast_coolers`; and for every shipped definition with a `[fuel_cell]`, hydrogen rate × 0.07 kg/L × 120 MJ/kg = `power_w + waste_heat_w` within 1 %.
- [ ] **Step 2:** Implement `[fuel_cell] waste_heat_w` (required): 1667 for `FuelCell`, 8000 for `FuelCellArray`; `input(cold_bus, waste_heat_w)` on the cell.
- [ ] **Step 3:** Fixture crafts that fly on a fuel cell alone now need a radiator: add one to the craft, do not weaken the rule. `cargo test --workspace`; expected PASS.
- [ ] **Step 4:** Update the specs; commit `feat(power): fuel cells make heat (POW-14)`.

### Task 7: Served, shown and switched

**Files:** Modify `proto/nova_topics.proto`, `topics.rs`, `preview.rs`, `ui/packages/topic-client` (types, `mock/`), `ui/apps/nova/src/components/thermal/{thermal-model.ts,ThermalViewServer.svelte}`, `EditorVesselPanel`; create `thermal/ThermalViewEditor.svelte`. Specs: `thermal.md` THERM-6 and a new THERM-9 (the editor's budget), `ui-design.md` §5 and the editor's rack, `topic-protocol.md`.

**Interfaces produced:**

```proto
message CoolantStatus { double litres = 1; double capacity = 2; Ramp cold = 3; }           // J; absent with no ammonia
message EvaporatorStatus { uint32 part = 1; bool on = 2; double cooling = 3; double rated = 4; double litres_per_s = 5; }
message FuelCellHeat { uint32 part = 1; double heat = 2; }
// VesselThermal: coolant = 8, evaporators = 9, fuel_cells = 10; RadiatorStatus: rated = 7 (its best), capacity stays its rating now
message ThermalBudget { double made = 1; double rejected_vacuum = 2; double rejected_sunlit = 3; double coolant_j = 4; double evaporators = 5; }  // EditorCraft.thermal_budget
```

- [ ] **Step 1:** Failing server tests in `tests/topics.rs`: the frame's `cold` ramp evaluated at a later UT equals the server's own level; `made` includes fuel cells; the budget for one `FuelCell` + `radPanelLg` + 100 L ammonia is made 1667, vacuum 1000, coolant 11 280 000 J.
- [ ] **Step 2:** Implement; `just ui-proto`.
- [ ] **Step 3:** Failing tests in `thermal-model.test.ts`: `coolant` is `{ warm, litres, state: 'warming' | 'cooling' | 'steady', eta? }` with 41 % warm and 500 W of excess on 100 L giving an eta of 13 310 s; no ammonia gives `coolant === undefined`; an evaporator row's control asks for `{ parts: [id], on: true }`; the editor's model gives `lasts` = coolant_j ÷ (made − rejected), undefined when radiators cope.
- [ ] **Step 4:** Implement the views with the existing pieces only (`SegmentGauge`, `Subheading`, `Chip`), laid out as design §10. The coolant gauge is cold left, so low is the alarm, as `headroom` is for an RTG; the figure beside it is the warm percentage.
- [ ] **Step 5:** `just server-test && just ui-test && just ui-test-server && just ui-typecheck && just ui-build`. Expected PASS. Screenshots of flight and editor from `just ui-dev` into `tmp/`, looked at against `specs/ui-design.md`.
- [ ] **Step 6:** Commit `feat(ui): coolant, evaporators and the editor's thermal budget (THERM-6, THERM-9)`.

### Task 8: KSP's side and the finish

**Files:** Modify `plugins/Nova.Client/Install.cs` (`DeploySeconds` for a radiator's `deploy_animation`, as for panels), `server/nova-server/src/catalog.rs` (accept it for radiators), `tools/ksp-harness/src/nova.rs` (scenario), `CLAUDE.md`, `specs/roadmap.md`.

- [ ] **Step 1:** Add scenario `full/radiator` (`Install::Full`): build a craft with `foldingRadSmall` and `NovaEvaporator`, launch, extend the radiator; require that the server's deploy takes a time above 0 s equal to the animation KSP reported, that KSP's part is at the animation's end after it, that an ammonia tank and the evaporator switch show on `VESSEL_THERMAL`, and that the server logged no warning about either part.
- [ ] **Step 2:** `just scenario full/radiator`. Expected FAIL (it unfolds at once). Implement; expected PASS.
- [ ] **Step 3:** `just test`, `just viewer-cases`, `just scenario client flight editor`. Expected PASS.
- [ ] **Step 4:** Update CLAUDE.md's Heat bullet to the new design (cold bus, producers' ranks, one attitude, steps, `thermal.rs`), the roadmap, and close or update issues #116, #156, #157, #146, #77, #68 as each now stands. File `porting` issues for what the specs now say and the code does not.
- [ ] **Step 5:** Commit `feat(client): radiators unfold at their own pace (THERM-3)`, body `Closes #157`. Then use superpowers:finishing-a-development-branch.
