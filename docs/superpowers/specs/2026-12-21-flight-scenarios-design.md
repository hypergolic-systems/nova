# Flight scenarios, and the autopilot that flies them

## Intent

Nova's physics is judged today by vessels that sit on the pad or fall onto it. Nothing flies a craft as a player does, sets it down, and says whether the ground behaved. This work adds the first such flight, a hop from the pad to level grass and back, as the before-and-after check for the contact rewrite (#229).

It is the first of many flight tests. So the harness gets what a growing set of scenarios needs, and the part that flies the craft is a crate the server can embed later as Nova's own autopilot (in the manner of MechJeb).

## Goals

- One command flies the landing and gives a verdict from the server's physics, tick by tick. It needs no KSP: KSP only observes, so having it in the loop is an option (owner, 2026-12-21).
- Adding a flight scenario means writing what is flown and what must hold: no recipe, no copied steering, no copied measuring.
- A failed run leaves what is needed to study it.
- The autopilot is pure and deterministic, and knows nothing of KSP, the harness or a socket.

## Non-goals

- No autopilot for the player yet: no commands, topics, UI, saved maneuver nodes (#98) or behaviour spec. That is its own design, on the foundations laid here.
- No landing legs, slopes (#228) or ascent to orbit.
- No fix to the contacts. This measures them.

## Anti-goals

- A test that passes because its limits were set from what the physics does today.
- An autopilot that cheats: it gets what an autopilot in the server would have, and acts only through the player's stick and throttle.
- Attitude control masking the ground: once the craft is down, nothing but the ground may hold it.

## Approaches

**Where the steering lives.**
1. *In the scenario.* Least work, but every scenario grows its own.
2. *A pure crate, called by the harness now and the server later.* **Chosen** (owner, 2026-12-21: an autopilot in the server is wanted eventually).
3. *In the server now.* Needs commands, a spec and rules for who holds the controls, none of them designed.

**How the craft arrives at the ground.** Flown, not dropped with `DevSetMotion`: a drop skips the thrust, the cut-off and the drift that a real landing has.

**How contact is judged.** From a replay of the flight's journal (`--trace physics`: every step's motion, forces and contact points), not by polling KSP, which misses anything shorter than a poll.

## 1. Scenarios

**Names.** A scenario is `suite/name`: `landing/flat`. The existing `nova-*` scenarios are renamed the same way (`nova-pad` becomes `viewer/pad`, `nova-editor-crew` becomes `editor/crew`), in a commit of their own that changes no behaviour.

**A scenario says what it needs.** For one that runs in KSP, the install it runs on (pruned, aero, full), its environment, and whether it needs a KSP of its own are fields of `Scenario`. Today they are spread over the justfile's recipes. The runner prepares each install, groups scenarios by it, and boots one KSP per group.

    just scenarios                        # list, by suite
    just scenario landing/flat            # one
    just scenario landing viewer/pad      # a suite and one more
    just scenario landing/flat --repeat 5 # the same, five times in one KSP

These replace the `harness-nova*` recipes, whose install steps move into the runner. `harness-smoke*`, `harness-run*` and `harness` stay.

**With or without KSP.** A flight scenario is written once, against one flight interface with two backends:

- *No KSP*, the default: a real `nova-server` in lockstep, with the scripted client as its viewer. Fast and repeatable.
- *KSP*, with `--ksp`: the same flight with KSP connected, which adds the checks of what KSP draws.

Flying, the journal, the replay and the judging are the same in both; where the two verdicts differ, that is a finding. Scenarios about KSP itself (`viewer`, `editor`, `fleet`) say that they need it.

Without KSP the ground is the scripted client's synthetic one, or real ground kept from an earlier KSP run. That is stock's data: it stays on the machine and is never checked in. The result says which ground was flown on.

**Known failures.** A scenario may name the issue that blocks it (`blocked_by: 229`). It still runs. Failing is reported as expected and does not fail the run; passing is reported as unexpected and does, so the mark is removed.

**What a run leaves.** One directory per scenario and repeat: its metrics and checks as JSON, the server's log, the journals and any traces. On failure also the `nova-server` that recorded them, since only that binary can replay them.

**Shared flight code** goes in one module, `flight`, taken from what `nova.rs` and `nova_viewer.rs` already do: get to the pad, read the server's truth, wait on the clock, send input, take a journal, read a trace.

## 2. The autopilot crate

`server/nova-autopilot`: the foundations of a MechJeb for Nova's server (owner, 2026-12-21). No IO, no clock, no dependency on `nova-server`, which will depend on it. Two halves: **maneuver planning** and the **flight autopilot**.

### Maneuver planning

Pure functions from an orbit, a time and a goal to a maneuver: when, and what change of velocity in the orbit's own prograde, normal and radial directions. The foundations are the single-orbit ones (circularise, change apoapsis or periapsis, change inclination or plane), a transfer to another orbit about the same body (Hohmann, and Lambert between two positions), and how a burn of finite length is centred on its node given thrust, exhaust velocity and mass. Orbits and bodies are `nova-sim`'s; no second Kepler. A plan is checked by propagating the orbit it makes, never by its own arithmetic.

Executing a maneuver (point, wait, burn, cut off) is a program of the flight autopilot, below.

### The flight autopilot

The caller steps it with the vessel's state and gets a command back.

- **In:** UT; the body's gravity and spin; the vessel's position, velocity, attitude and turn rate; its mass, centre of mass, available thrust and turning authority; the ground's height under it; whether it touches.
- **Guidance** decides where the thrust should point and how much there should be. First programs: climb to a height, translate to a place, descend to a touchdown speed, cut off at contact. A flight is a list of them.
- **Pilot** turns that into stick and throttle, allowing for the delay before an input acts.

The two are separate because an embedded autopilot would keep the guidance and hand its direction to the server's own attitude control (CTL-8), not to a stick.

**Tests, without KSP.** The crate against a small rigid-body model in its own tests: it arrives within its limits, never exceeds its lean, and copes with the input delay. And one hop against a real `nova-server` in lockstep through the scripted client, on synthetic ground. That flight takes seconds, so it is also the quick loop for working on #229.

## 3. `landing/flat`

**Craft:** `attitude-stock` (probe core, FL-T400, LV-T45, RCS). It lands on its engine bell on purpose: that is the failure seen in play. A version with landing legs follows once there are legs, so the craft is a parameter of the landing.

**Sites:** before launch the scenario samples the terrain east and north of the pad and takes the nearest level place clear of the launch site's scenery: under 0.2° over 20 m, on one terrain facet. If there is none it fails, naming the best it found.

**Flight:** climb to about 100 m, lean at most 5° to translate, stop over the site, come down quickly and slow for the last 10 m.

| Touchdown | Where | Speed |
|---|---|---|
| 1 | grass | 0.5 m/s |
| 2, after a hop to 10 m | grass | 1 m/s |
| 3, after a hop to 10 m | grass | 2 m/s |
| 4, after flying back | the pad's scenery | 1 m/s |

Fuel allows about 200 s of flight, which is why only the last metres are slow. Between touchdowns it stands for 60 s, engine off.

**At the first contact** the engine is cut, the stick let go, and SAS and RCS switched off.

**Each touchdown must hold:**
1. It was a fair landing: vertical speed within 0.2 m/s of the table, sideways under 0.1 m/s, lean under 1°. Otherwise the autopilot failed, not the ground, and the report says so.
2. No part or joint is lost.
3. From engine cut-off, the energy of its motion against the turning ground, height included, never rises above what it had at contact, nor from what it had got down to by more than 0.1 J (beyond what the mean motion of a step can hide of it: a quarter of the energy of the change of motion across the step).
4. From contact, its centre of mass never moves sideways faster than it did at contact, beyond what tipping flat onto its base accounts for.
5. Within 5 s it is at rest, its axis within 0.2° of square to the ground under it.
6. For the 60 s after that it creeps under 1 mm, and does not rock: under 1 mm/s at the root.
7. With KSP in the loop, KSP draws it within 2 mm of the server, beyond the read-back's known constant (#249).

These come from what a rigid craft on flat ground must do. They are stricter than `viewer/pad` allows today because of #223, so `landing/flat` is expected to start out blocked by #229. If it passes, #229's reach is smaller than thought.

## Order of work

1. The scenario runner and the renames.
2. The autopilot crate: its interface first, then the flight autopilot and its lockstep hop, then maneuver planning. It goes on beside step 1.
3. `landing/flat`, its first runs, and what they show written up on #229.

## Left to the builder

The control laws and gains, the trace reader's shape, module boundaries inside the harness, and the exact list of renames.
