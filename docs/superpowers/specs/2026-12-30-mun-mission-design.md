# A mission to the Mun and back, flown against the server

## Intent

Nova's tests check one system at a time: a hop, a landing, a burn, a transfer on rails. Nothing flies a whole mission, so nothing finds what goes wrong only when the systems meet: staging during an ascent, a warp between two burns, a change of body with a vessel in flight, a landing on another body's made ground, a launch from it. This adds that flight, with no KSP.

It is the first of the larger tests, and the skills it needs are the autopilot's from then on.

## Goals

- `just scenario mission/mun` flies a crewed craft from the pad to the Mun and home, and gives a verdict on every phase.
- It is flown as a player flies: stick, throttle, staging, legs, SAS and RCS, warp. No development command moves the vessel.
- A phase that fails can be flown again by itself, from a save made at its start.
- Nova has parachutes: stock's five, designed, shipped and used by the mission.
- The flying is `nova-autopilot`'s, pure, and knows nothing of this craft or of the harness.

## Non-goals

- Cutting a parachute away, a player's own settings for one, a parachute's failures, wear or repacking.
- Heating (#182), docking, science, a probe's store of commands.
- An optimal ascent or transfer. It has to arrive within its fuel, not win.
- Maneuver nodes on the server (#98), or an autopilot for the player.
- KSP in the loop.

## Anti-goals

- A mission that passes because a limit was set from what the server does today.
- A phase quietly helped along: a refill, a placement, a retry until it works.
- One that reports only "failed" after minutes of flight.

## Approaches

1. **One continuous flight with a save at each phase.** Chosen (owner, 2026-12-30). It finds what carries over from one phase to the next, and the saves make a late phase quick to work on.
2. *Separate scenarios, each placed at its start by a development command.* Quicker, but every phase begins from a clean state, which is what hides these faults.
3. *Orders worked out beforehand and played back.* Little autopilot, but any change to the physics breaks it, and it says nothing about why.

The owner also decided that the first version comes home.

## The craft

A fixture, `mun-rocket`, built from stock parts that have Nova definitions: a Mk1 pod with a pilot, a parachute, a lander with legs that also flies home, and the stages that take it to the Mun. Its margins are worked out from its parts and the solver's stage figures, not found by trying.

Its parachute is the shipped Mk16. A crewed pod, because a pilot gives authority with no link home, and the Mun hides a craft from Kerbin.

## The parachutes

Stock's five parachutes get Nova definitions (the owner asked for this on 2026-12-30). They are the first shipped ones; the aero tests' stand-in goes.

**One rule sizes them.** A main canopy brings its rated mass down at 8 m/s at Kerbin's sea level: 300 m² for each tonne at a drag coefficient of 0.8. (A Mercury capsule, about a tonne, came down under 290 m² at about 9 m/s.) A drogue has a twentieth of the canopy of the main for the same mass, which gives 36 m/s: it slows and steadies, and does not land anything.

| Part | Mass | Rated for | Canopy | Alone, at sea level |
|---|---|---|---|---|
| Mk16 (`parachuteSingle`) | 100 kg | 1 t | 300 m² | 8 m/s |
| Mk2-R (`parachuteRadial`) | 100 kg | 1 t | 300 m² | 8 m/s |
| Mk16-XL (`parachuteLarge`) | 300 kg | 3 t | 900 m² | 8 m/s |
| Mk12-R (`radialDrogue`) | 75 kg | 1 t | 15 m² | 36 m/s |
| Mk25 (`parachuteDrogue`) | 200 kg | 3 t | 45 m² | 36 m/s |

Masses and strengths are stock's. Canopies add up, so a craft of 6 t wants two XL, and twice the rated mass lands at 11 m/s.

| | Main | Drogue |
|---|---|---|
| Opens a little (reefed) in air of | 0.04 atm (17.6 km at Kerbin) | 0.02 atm (21.2 km) |
| Reefed share of its drag | 5 % | 30 % |
| Opens fully at | 1000 m above the ground | 2500 m above the ground |
| Time each opening takes | 4 s | 2 s |
| Torn off above | 20 kPa | 40 kPa |

What that means for a player, from a point-mass descent of a Mk1 pod back from the Mun:
- With its lowest point aimed 30 km up, the pod can arm its Mk16 in space and live: the canopy meets 16 kPa and the pod about 10 g. A drogue first makes it 7 g.
- Aimed straight at the ground, a canopy armed in space meets 39 kPa and is torn off. Waiting until the pod is slow saves it. That is a mistake a player can see and correct.

**Two changes to how a parachute works:**
1. *Height is above the ground* beneath the vessel, or above the sea, not above sea level (#193). Today a chute over a 3 km plateau never opens fully.
2. *The reefed opening takes time as well.* Today it is there from one tick to the next, which is a blow of several g that is nobody's design.

## The phases

| Phase | Ends when |
|---|---|
| Ascent | in orbit clear of the air, staged on the way |
| Transfer | on a path that meets the Mun |
| Capture | in a low orbit of the Mun |
| Landing | at rest on its legs on Nova's own ground |
| Stay | it has stood through a warp |
| Return | off the Mun, on a path whose lowest point is in Kerbin's air |
| Home | down under its parachute, the pilot alive |

Coasts are warped. A save is made at the start of each phase.

## What must hold

In every phase:
1. The orbit or place it ends in is the one planned, within what the plan's own errors account for.
2. The propellant burnt is what the rocket equation gives for the change of velocity, at the engine's rating.
3. No part is lost that was not staged, and the pilot is aboard.
4. No tick stalls the server.
5. The save made at its start loads to the same world, by the server's own account of it.

On the Mun, the landing is judged as `landing/legs-*` are. At the end the flight's journal replays to the same end.

A fault in the server that this finds is filed as an issue with the phase's save and journal, and marks the scenario `blocked_by` if it stops it.

## Order

The parachutes, beside the first of the flying. Then ascent; transfer and capture; landing and stay; return and home. Each is a scenario that can be run when it is done.

## Left to the builder

The parts of the craft, the control laws, the search for the transfer, and the limits' numbers, each with its reason beside it.
