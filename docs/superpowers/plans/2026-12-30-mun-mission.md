# Mun mission: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `just scenario mission/mun` flies a crewed rocket from the pad to the Mun, lands, stays, and comes home, judging every phase.

**Architecture:** New planning functions and flight programs in `nova-autopilot` (pure). A `mission` module in `ksp-harness` runs them against a real `nova-server --lockstep` on Nova's ground through the scripted client: it stages, warps, saves and judges, and steers nothing. The rocket is a fixture craft.

**Tech Stack:** Rust; `nova-autopilot`, `nova-terrain`, `nova-server` (lockstep), `nova-scripted-client`, `ksp-harness`.

**Spec:** `docs/superpowers/specs/2026-12-30-mun-mission-design.md`

## Global Constraints

- No development command moves, refills or repairs the vessel in a mission. Only throttle, stick, Stage, SetLegs, SetSas, SetRcs, SetWarp, SaveAs, LoadGame, Launch.
- `nova-autopilot` stays pure: no IO, no clock, nothing about one craft, no dependency on `nova-server`.
- Every limit has its reason in a comment beside it; none is set from what a run gave.
- The server runs on Nova's ground (`--terrain` not given).
- `data/` gains the five parachutes of the design and nothing else. Their figures are the design's, never tuned to a run. A server fault found on the way becomes a GitHub issue with the phase's save and journal, not a workaround.
- SI units; `cargo test --workspace` and `just scenario landing` stay green.

## The rocket, on paper

| Stage | Parts | Mass at ignition | Change of velocity |
|---|---|---|---|
| Booster | Rockomax64.BW, engineLargeSkipper.v2, adapterSize2-Size1, Decoupler.1 | 53.4 t (1.24 g) | 4000 m/s |
| Transfer | fuelTank.long, liquidEngine3.v2, Decoupler.1 | 8.4 t | 1850 m/s |
| Lander | fuelTank, liquidEngine3.v2, 4 landingLeg1-2, solar panels | 3.9 t | 2020 m/s (1960 after 4 % boil-off) |
| Pod | mk1pod.v2, parachuteSingle, on Decoupler.1 | 1.0 t | none |

Needed: about 3400 to orbit, 860 to the Mun, 310 to capture (4570 of 5850); then 790 to land, 720 to orbit, 280 home (1790 of 1960). What the transfer stage has left after the capture, up to about 1200, goes to the way down first, and is the real reserve. The least an ascent from the Mun can cost is about 590; `Ascend` spends its first 60 m/s straight up.

The pod's battery runs its avionics for 3.3 h and the way to the Mun takes about 8, so the lander carries panels (eight solarPanels5, 90 W each in full sun, round the tank: some always face it). The adapter is a tank too, and is counted as one.

**The parachute** is the shipped Mk16 (Task 4): 300 m², 8 m/s under this pod, whose tolerance is 14 m/s.

## Order

Each line needs the ones above it; tasks on one line run side by side, each in its own worktree under `.worktrees/`, and are merged into `mun-mission` as each passes its review.

1. Tasks 1, 2, 3, 4
2. Tasks 5 (after 4) and 6 (after 1)
3. Task 7 (after 1 and 5)
4. Task 8 (after 2 and 7), then 9 (after 3 and 6), then 10

## Review Focus

1. A stage runs dry in the middle of a burn: the burn goes on with the next stage and still ends on its orbit. (Task 1)
2. The Mun's sphere of influence is entered during a warp: the state the autopilot gets next is in the Mun's frame, and nothing flies on the old body. (Task 8)
3. The place under the descent is a slope or a crater wall: it goes to level ground near by, or says there is none within reach. (Task 9)
4. A save is loaded for a phase and is not of that phase (a landed vessel for `capture`): refused with what it found, before anything is flown. (Task 7)
5. The return meets Kerbin over sea or over high ground: both are homes, and the parachute is open before the ground. (Task 10)

---

### Task 1: Ascent and staging in the autopilot

**Files:** Modify `server/nova-autopilot/src/{flight,guidance}.rs`; test `server/nova-autopilot/tests/ascend.rs` (on the rigid-body model in `tests/model`, given an air density that halves every 5 km and a stage that can run dry).

**Produces:**
- `Program::Ascend { apoapsis: f64, air: f64, inclination: f64 }`: apoapsis radius (m), depth of the air (m), plane (rad). Straight up to 60 m/s, then a turn whose pitch follows altitude (90° at the start to 0° at 0.65 of `air`), never more than 5° off the velocity against the air while below half of `air`; the throttle eases as the apoapsis nears. Done when the apoapsis is reached and the vessel is above `air`.
- `Doing::Ascending`, `Doing::Coasting`.
- `Status::spent: bool`: thrust has been wanted for 0.3 s and there is none. The caller stages. `Ascend` and `Execute` raise `Fault::Thrust` only after 5 s of it.

- [ ] Write `an_ascent_ends_above_the_air_at_its_apoapsis` (apoapsis within 1 km of 680 km; the velocity spent and what a circle there still takes come to under 3600 m/s, the 3400 of the rocket's budget with its margin; no fault), `it_keeps_its_nose_to_the_wind_low_down` (5° + 1° for the loop), `a_stage_that_runs_dry_is_said_and_the_ascent_goes_on`, `a_burn_goes_on_over_a_staging` (`Execute`, final orbit's apsides within 200 m, as `hop.rs` asks).
- [ ] `cargo test -p nova-autopilot --test ascend`: they fail to compile.
- [ ] Implement. Run again, then `cargo test -p nova-autopilot`: all pass.
- [ ] Commit.

### Task 2: Planning to a moon and back

**Files:** Create `server/nova-autopilot/src/moon.rs`; test `server/nova-autopilot/tests/moon.rs`.

**Produces:**
- `struct Moon { mu: f64, sphere: f64, orbit: OrbitalElements }`
- `to_moon(mu, from: &OrbitalElements, moon: &Moon, periapsis: f64, after: f64) -> Result<Maneuver, PlanError>`: from `hohmann_window`, then a search over time and prograde for the periapsis about the moon.
- `from_moon(mu, orbit: &OrbitalElements, moon: &Moon, periapsis: f64, after: f64) -> Result<Maneuver, PlanError>`: a burn on an orbit about the moon whose path about the parent has that periapsis.
- `correct(mu, on: &OrbitalElements, moon: &Moon, periapsis: f64, at: f64) -> Result<Maneuver, PlanError>`: the smallest change at `at` that restores the periapsis at the moon.
- `correct_periapsis(mu, on: &OrbitalElements, periapsis: f64, at: f64) -> Result<Maneuver, PlanError>`: the smallest change at `at` that gives the orbit's own periapsis this radius; for the way home.
- `periapsis_after(...)`, the one function all three search on: to the sphere's edge, across it, periapsis on the other side.

- [ ] Tests, each checked by stepping the vessel under one body's gravity at a time with RK4 and never by `moon.rs` itself: a transfer passes the Mun within 1 km of the periapsis asked; a return passes Kerbin within 1 km of its; a transfer spoiled by 1 m/s is put right by `correct` for under 10 m/s; an orbit that never reaches is `NoWindow`, not a panic.
- [ ] They fail; implement; `cargo test -p nova-autopilot` passes. Commit.

### Task 3: Level ground

**Files:** Create `tools/ksp-harness/src/flight/mission/{mod,site}.rs` (`mod.rs` holds only `pub mod site;` for now).

**Produces:** `site::level_near(terrain: &nova_terrain::Terrain, near: [f64; 3], reach: f64) -> Result<[f64; 3], String>`: unit directions fixed to the body, `reach` in metres over the ground. The nearest place within reach whose ground is under 3° over 10 m in every direction and is not over a cave. The same answer every time. The error is a sentence for a person: what was looked for, how far, and the least slope there was.

- [ ] Tests on the Mun's recipe: `the_place_found_is_level` (slope measured in the test from `Terrain::height` in 16 directions, by a function of its own); `it_finds_the_nearest` (the place itself, when that is level); `a_crater_wall_has_none_within_20_m`; `never_over_a_cave`.
- [ ] They fail; implement; `cargo test -p ksp-harness site` passes. Commit.

### Task 4: Parachutes

**Files:** Create `data/Parts/Stock/{parachuteSingle,parachuteRadial,parachuteLarge,radialDrogue,parachuteDrogue}.toml`; modify `server/nova-server/src/{core,world,save}.rs`, `proto/nova.proto` (`ParachuteState.since` is for both openings), `specs/design/aero.md` (AERO-16), `specs/part-data.md` and `tools/stock-census/README.md` where they say parachutes have no design; delete `tools/ksp-harness/fixtures/aero/parachuteSingle.toml`; modify `tools/ksp-harness/src/{install,nova_aero}.rs`, `server/nova-server/fixtures/extracted/attach-nodes.toml`.

**Consumes:** the two tables under "The parachutes" in the design: canopy, share, pressure, height, time and limit, all five parts. Drag coefficient 0.8. Dry mass, `[structure]`, animation and canopy transform names are stock's, from `~/games/KSP/GameData/Squad/Parts/Utility`; read ReStock's patch (`~/games/KSP-restock/GameData/ReStock/Patches/Utility/restock-parachutes.cfg`) and report if it renames any of them. Group `structural.landing`.

**Produces:** `ChuteState::Semi { since: f64 }`; `chute_share` ramps 0 to the reefed share over `deploy_s` from there, and from whatever share it had when the full opening began up to 1 over `deploy_s` (a chute armed low goes from one opening into the other without a jump). `Core::height_above_ground(&self, vessel) -> Option<f64>`: over Nova's ground `made_ground::surface_height` beneath the vessel, so over the sea it is the sea; on KSP's ground, that of the quads the server holds there, and sea level where it holds none.

AERO-16 becomes: "... armed, it opens to its semi-deployed share when the air is dense enough (its definition's least pressure), and fully below its definition's height above the ground or the sea beneath the vessel. Each opening takes its definition's deploy time, and its drag grows steadily through it."

- [ ] Server tests, citing AERO-16 and AERO-17: `a_chute_opens_fully_above_high_ground` (over ground at least 2 km up: fully open begun within one tick's fall of the definition's height above the ground); `over_the_sea_the_height_is_from_the_sea`; `an_opening_has_no_jump` (the share changes by no more than its rate times the tick, through both openings, also when armed below the full height); `a_half_open_chute_survives_a_save`.
- [ ] A test over every shipped parachute, by its own figures: a main lands its rated mass (dry mass × 10) at 8 m/s ± 5 % at Kerbin's sea level, and a drogue at 36 m/s ± 5 % (rated mass from the design's table, written in the test). The five load with no warning.
- [ ] They fail; implement; they pass, with `cargo test -p nova-server -p nova-aero`.
- [ ] The attach nodes of the five parts and of the rocket's (Task 5's list), from a headless KSP: `just extract-attach-nodes`, with `NOVA_PARTS` as it needs to be for `client/launch`'s staleness check to go on holding.
- [ ] The aero install uses the shipped definition. `just scenario aero/chute` passes, its expectations worked out from the definition it reads and not written in. (`aero/drag` fails on `main` already: #271.)
- [ ] Commit, with `Closes #193` and a note for #192 (wings remain).

### Task 5: The rocket

**Files:** Modify `server/nova-server/src/crafts.rs` (`MUN_ROCKET = "mun-rocket"`, added by `add_known` when its parts are known); test in `server/nova-server/tests/definitions.rs`.

**Consumes:** Task 4's Mk16 definition and extracted attach nodes. The parts are those of "The rocket, on paper".

**Produces:** craft `mun-rocket`, firing order: Skipper; Decoupler.1 with the transfer engine; Decoupler.1 with the lander engine; the pod's Decoupler.1; the parachute.

- [ ] Write `the_mun_rocket_has_the_figures_its_mission_needs`: `preview::craft_stages` with a pilot gives at least 5130 m/s before the lander's stage (4570 + 12 %) and 1900 m/s in it (1790 + 6 %, less than elsewhere because of the transfer stage's rest), and the first stage over 1.2 g. It fails: no such craft.
- [ ] Build the craft with `stack` and `on_surface`. The test passes; `client/launch`'s fixture is untouched.
- [ ] Commit.

### Task 6: Braking to a hover

**Files:** Modify `server/nova-autopilot/src/{flight,guidance}.rs`; test `server/nova-autopilot/tests/brake.rs`.

**Produces:** `Program::Brake { height: f64 }`: from a path that meets the ground, thrust against the ground speed, begun as late as 80 % of full thrust allows, ending nearly still at `height` over the ground.

- [ ] `brake.rs`: it ends within 50 m of its height at under 2 m/s, from 30 km orbits with thrust of 3 and 10 times the weight; with thrust under the weight it is `Fault::Thrust`.
- [ ] They fail; implement; `cargo test -p nova-autopilot` passes. Commit.

### Task 7: The mission runner, and `mission/ascent`

**Files:** Create `tools/ksp-harness/src/flight/mission/judge.rs`; modify `flight/mission/mod.rs`, `scenario.rs` (`Run::Mission(fn(&mut Mission) -> Result<()>)`), `flight/mod.rs`, `flight/lockstep.rs` (a start on Nova's ground), `main.rs`.

**Consumes:** Tasks 1 and 5.

**Produces:**
- `enum Phase { Ascent, Transfer, Capture, Landing, Stay, Return, Home }`
- `Mission::fly(&mut self, programs: Vec<Program>, limits: Limits) -> Result<Status>`: stages on `spent`.
- `Mission::coast(&mut self, until: f64) -> Result<()>`: hands off, warps, at real time 10 s before `until`.
- `Mission::orbit(&self) -> Result<(u32, OrbitalElements)>`; `Mission::begin(&mut self, phase: Phase) -> Result<()>` (saves as `mission-<phase>`, copies the save to the run's directory, checks the world reloads).
- `judge::{orbit, propellant, whole, ticks}`: each `(bool, String)` for `Report::judge`.
- `ksp-harness mission --from <phase> --save <file.nvs>`.

Limits: propellant within 2 % of the rocket equation over a burn in vacuum; a tick over 100 ms is a stall (five ticks' time); a reloaded world has the same vessel, mass to 1 g and orbit to 1 m.

- [ ] Unit tests in `judge.rs` for each judge, one that holds and one that does not; `a_save_of_another_phase_is_refused_by_name`.
- [ ] Implement; `cargo test -p ksp-harness` passes.
- [ ] `mission/ascent`: pad to a circular orbit at 100 km, both apsides within 2 km. The plane is within 0.5° of the Mun's: `to_moon` refuses more than 0.57°. `just scenario mission/ascent` passes, and `--repeat 2` gives the same metrics.
- [ ] Commit.

### Task 8: `mission/orbit`: transfer and capture

**Files:** Modify `tools/ksp-harness/src/flight/mission/mod.rs`; test there.

**Consumes:** `Mission`, `to_moon`, `correct`, `Program::Execute`.

- [ ] Transfer: burn; correct once halfway if the server's own trajectory has the periapsis over 2 km off; judge that the server's patches name the Mun, and that its periapsis agrees with the plan to 1 km.
- [ ] Capture: coast across the sphere's edge; check the snapshot's body is the Mun before any program is given a state; circularise at 30 km, apsides within 2 km.
- [ ] `just scenario mission/orbit` passes. Commit.

### Task 9: `mission/landing`: down, and the stay

**Files:** Modify `tools/ksp-harness/src/flight/mission/mod.rs`.

**Consumes:** `Program::Brake`, `site::level_near`.

- [ ] Before the deorbit burn, check the ground along the way in: `Brake` clears only what rises by less than its height over ground already crossed. Pick a site and a side to come from where that holds.
- [ ] The deorbit burn and the first of the braking are flown on the transfer stage, dropped when spent, or before the hover ends if it is not: never landed on.
- [ ] Fly: a site in daylight near the equator; deorbit burn; `Brake` to 500 m; legs; `Translate` to the level place; `Descend` at 1 m/s. Judge it with `touchdown.rs`'s `judged(true)` and `fair`.
- [ ] Stay: 60 s at real time, then one hour of warp: moved under 1 cm over the ground, all parts there, battery not empty.
- [ ] `just scenario mission/landing` passes. This is the first powered landing on Nova's ground: comment on #263. Commit.

### Task 10: `mission/mun`: home

**Files:** Modify `tools/ksp-harness/src/flight/mission/mod.rs`; `CLAUDE.md` (the suite, its craft, `--from`).

**Consumes:** `Ascend` with `air: 0.0`, `from_moon`. With no air the vessel is level a tenth of the way up, and `Ascend` does not look at the ground ahead: check the ground along the way out is clear of the path, and choose the direction by it.

- [ ] Return: `Ascend` to 20 km over the Mun; `from_moon` for a periapsis 30 km over Kerbin; `correct_periapsis` once, after leaving the Mun's sphere, if it is over 2 km off.
- [ ] Home: stage the pod off above the air; hands off through it; arm the parachute under 250 m/s; judge the canopy open before the ground, the touch under 10 m/s, the pilot alive, the situation landed or splashed.
- [ ] A test from a save of `home` with the pod's path set 60° further round, so that one comes down on land and one in the sea. This is a probe beside the mission, not in it, and the only place a development command is allowed.
- [ ] The journal replays to the same last snapshot.
- [ ] `just scenario mission/mun` passes twice with the same metrics. Record the time it takes.
- [ ] `cargo test --workspace`, `just scenario landing`. Commit.
