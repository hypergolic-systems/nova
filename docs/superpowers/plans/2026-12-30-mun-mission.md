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
- Nothing is added to `data/`. A server fault found on the way becomes a GitHub issue with the phase's save and journal, not a workaround.
- SI units; `cargo test --workspace` and `just scenario landing` stay green.

## The rocket, on paper

| Stage | Parts | Mass at ignition | Change of velocity |
|---|---|---|---|
| Booster | Rockomax64.BW, engineLargeSkipper.v2, adapterSize2-Size1, Decoupler.1 | 53.4 t (1.24 g) | 4000 m/s |
| Transfer | fuelTank.long, liquidEngine3.v2, Decoupler.1 | 8.4 t | 1850 m/s |
| Lander | fuelTank, liquidEngine3.v2, 4 landingLeg1-2, solar panels | 3.9 t | 2020 m/s (1960 after 4 % boil-off) |
| Pod | mk1pod.v2, parachuteSingle, on Decoupler.1 | 1.0 t | none |

Needed: about 3400 to orbit, 860 to the Mun, 310 to capture (4570 of 5850); then 700 to land, 620 to orbit, 280 home (1600 of 1960).

The pod's battery runs its avionics for 3.3 h and the way to the Mun takes about 8, so the lander carries panels (eight solarPanels5, 90 W each in full sun, round the tank: some always face it). The adapter is a tank too, and is counted as one.

**The parachute is a stand-in.** No shipped part has a parachute definition (#192), and the aero suite's stand-in (50 m²) would bring this pod down at 20 m/s, over its 14 m/s tolerance. The mission has its own stand-in file with 300 m², about the main canopy of a Mercury capsule, whose mass was much the same: 8 m/s. It is a fixture, never in `data/`.

## Review Focus

1. A stage runs dry in the middle of a burn: the burn goes on with the next stage and still ends on its orbit. (Task 1)
2. The Mun's sphere of influence is entered during a warp: the state the autopilot gets next is in the Mun's frame, and nothing flies on the old body. (Task 5)
3. The place under the descent is a slope or a crater wall: it goes to level ground near by, or says there is none within reach. (Task 6)
4. A save is loaded for a phase and is not of that phase (a landed vessel for `capture`): refused with what it found, before anything is flown. (Task 3)
5. The return meets Kerbin over sea or over high ground: both are homes, and the parachute is open before the ground. (Task 7)

---

### Task 1: Ascent and staging in the autopilot

**Files:** Modify `server/nova-autopilot/src/{flight,guidance}.rs`; test `server/nova-autopilot/tests/ascend.rs` (on the rigid-body model in `tests/model`, given an air density that halves every 5 km and a stage that can run dry).

**Produces:**
- `Program::Ascend { apoapsis: f64, air: f64, inclination: f64 }`: apoapsis radius (m), depth of the air (m), plane (rad). Straight up to 60 m/s, then a turn whose pitch follows altitude (90° at the start to 0° at 0.65 of `air`), never more than 5° off the velocity against the air while below half of `air`; the throttle eases as the apoapsis nears. Done when the apoapsis is reached and the vessel is above `air`.
- `Doing::Ascending`, `Doing::Coasting`.
- `Status::spent: bool`: thrust has been wanted for 0.3 s and there is none. The caller stages. `Ascend` and `Execute` raise `Fault::Thrust` only after 5 s of it.

- [ ] Write `an_ascent_ends_above_the_air_at_its_apoapsis` (apoapsis within 1 km of 680 km, periapsis altitude above 0, no fault), `it_keeps_its_nose_to_the_wind_low_down` (5° + 1° for the loop), `a_stage_that_runs_dry_is_said_and_the_ascent_goes_on`, `a_burn_goes_on_over_a_staging` (`Execute`, final orbit's apsides within 200 m, as `hop.rs` asks).
- [ ] `cargo test -p nova-autopilot --test ascend`: they fail to compile.
- [ ] Implement. Run again, then `cargo test -p nova-autopilot`: all pass.
- [ ] Commit.

### Task 2: The rocket

**Files:** Modify `server/nova-server/src/crafts.rs` (`MUN_ROCKET = "mun-rocket"`, added by `add_known` when its parts are known); create `tools/ksp-harness/fixtures/mission/parachuteSingle.toml` and `attach-nodes.toml`; test in `server/nova-server/tests/definitions.rs`.

**Produces:** craft `mun-rocket`, firing order: Skipper; Decoupler.1 with the transfer engine; Decoupler.1 with the lander engine; the pod's Decoupler.1; the parachute.

- [ ] Get the nodes of the six parts not yet extracted, from a headless KSP: `just extract-attach-nodes all target/all-nodes.toml`, and copy those parts' entries only.
- [ ] Write `the_mun_rocket_has_the_figures_its_mission_needs`: `preview::craft_stages` with a pilot gives at least 5130 m/s before the lander's stage (4570 + 12 %) and 1800 m/s in it (1600 + 12 %), and the first stage over 1.2 g. It fails: no such craft.
- [ ] Build the craft with `stack` and `on_surface`. The test passes; `client/launch`'s fixture is untouched.
- [ ] Commit.

### Task 3: The mission runner, and `mission/ascent`

**Files:** Create `tools/ksp-harness/src/flight/mission/{mod,judge}.rs`; modify `scenario.rs` (`Run::Mission(fn(&mut Mission) -> Result<()>)`), `flight/mod.rs`, `flight/lockstep.rs` (a start on Nova's ground, with the mission fixtures), `main.rs`.

**Consumes:** Tasks 1 and 2.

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
- [ ] `mission/ascent`: pad to a circular orbit at 100 km, both apsides within 2 km. `just scenario mission/ascent` passes, and `--repeat 2` gives the same metrics.
- [ ] Commit.

### Task 4: Planning to a moon and back

**Files:** Create `server/nova-autopilot/src/moon.rs`; test `server/nova-autopilot/tests/moon.rs`.

**Produces:**
- `struct Moon { mu: f64, sphere: f64, orbit: OrbitalElements }`
- `to_moon(mu, from: &OrbitalElements, moon: &Moon, periapsis: f64, after: f64) -> Result<Maneuver, PlanError>`: from `hohmann_window`, then a search over time and prograde for the periapsis about the moon.
- `from_moon(mu, orbit: &OrbitalElements, moon: &Moon, periapsis: f64, after: f64) -> Result<Maneuver, PlanError>`: a burn on an orbit about the moon whose path about the parent has that periapsis.
- `correct(mu, on: &OrbitalElements, moon: &Moon, periapsis: f64, at: f64) -> Result<Maneuver, PlanError>`: the smallest change at `at` that restores the periapsis at the moon.
- `periapsis_after(...)`, the one function all three search on: to the sphere's edge, across it, periapsis on the other side.

- [ ] Tests, each checked by stepping the vessel under one body's gravity at a time with RK4 and never by `moon.rs` itself: a transfer passes the Mun within 1 km of the periapsis asked; a return passes Kerbin within 1 km of its; a transfer spoiled by 1 m/s is put right by `correct` for under 10 m/s; an orbit that never reaches is `NoWindow`, not a panic.
- [ ] They fail; implement; `cargo test -p nova-autopilot` passes. Commit.

### Task 5: `mission/orbit`: transfer and capture

**Files:** Modify `tools/ksp-harness/src/flight/mission/mod.rs`; test there.

**Consumes:** `Mission`, `to_moon`, `correct`, `Program::Execute`.

- [ ] Transfer: burn; correct once halfway if the server's own trajectory has the periapsis over 2 km off; judge that the server's patches name the Mun, and that its periapsis agrees with the plan to 1 km.
- [ ] Capture: coast across the sphere's edge; check the snapshot's body is the Mun before any program is given a state; circularise at 30 km, apsides within 2 km.
- [ ] `just scenario mission/orbit` passes. Commit.

### Task 6: `mission/landing`: down, and the stay

**Files:** Modify `server/nova-autopilot/src/{flight,guidance}.rs`, `tools/ksp-harness/src/flight/mission/mod.rs`; create `mission/site.rs`; test `server/nova-autopilot/tests/brake.rs`.

**Produces:**
- `Program::Brake { height: f64 }`: from a path that meets the ground, thrust against the ground speed, begun as late as 80 % of full thrust allows, ending nearly still at `height` over the ground.
- `site::level_near(terrain: &Terrain, near: Place, reach: f64) -> Result<Place, String>`: under 3° over 10 m, not over a cave.

- [ ] `brake.rs`: it ends within 50 m of its height at under 2 m/s, from 30 km orbits with thrust of 3 and 10 times the weight; with thrust under the weight it is `Fault::Thrust`.
- [ ] `site.rs`: on the Mun it finds a place whose slope, measured apart, holds; inside a steep crater wall with a reach of 20 m it says there is none.
- [ ] Fly: a site in daylight near the equator; deorbit burn; `Brake` to 500 m; legs; `Translate` to the level place; `Descend` at 1 m/s. Judge it with `touchdown.rs`'s `judged(true)` and `fair`.
- [ ] Stay: 60 s at real time, then one hour of warp: moved under 1 cm over the ground, all parts there, battery not empty.
- [ ] `just scenario mission/landing` passes. This is the first powered landing on Nova's ground: comment on #263. Commit.

### Task 7: `mission/mun`: home

**Files:** Modify `tools/ksp-harness/src/flight/mission/mod.rs`; `CLAUDE.md` (the suite, its craft, `--from`).

**Consumes:** `Ascend` with `air: 0.0`, `from_moon`.

- [ ] Return: `Ascend` to 20 km over the Mun; `from_moon` for a periapsis 30 km over Kerbin; correct once if it is over 2 km off.
- [ ] Home: stage the pod off above the air; hands off through it; arm the parachute under 250 m/s; judge the canopy open before the ground, the touch under 10 m/s, the pilot alive, the situation landed or splashed.
- [ ] A test from a save of `home` with the pod's path set 60° further round, so that one comes down on land and one in the sea. This is a probe beside the mission, not in it, and the only place a development command is allowed.
- [ ] The journal replays to the same last snapshot.
- [ ] `just scenario mission/mun` passes twice with the same metrics. Record the time it takes.
- [ ] `cargo test --workspace`, `just scenario landing`. Commit.
