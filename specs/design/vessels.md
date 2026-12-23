# Vessels

What a vessel is, how vessels come into being and end, and which vessel the player flies. How rules are written and kept: [`README.md`](README.md). A vessel separated by staging a decoupler is in [`staging.md`](staging.md) (STAGE-9 to STAGE-14).

## 1. Break-up

**VES-1.** A vessel that physics breaks apart (a joint failing under its load, parts destroyed in a crash) becomes the pieces it broke into, each a vessel of its own. The piece that holds the vessel's root part stays the vessel; every other piece is a new vessel. If the root part itself is destroyed, every piece is a new vessel and the vessel ends. If the vessel being flown ends in a break-up, the game chooses what the player flies next: a piece of that break-up that can be controlled (the most massive); otherwise the nearest controllable, stable vessel; otherwise the flight ends at the tracking station. Wreckage that cannot be controlled is never flown. A piece of "that break-up" is one split off in the 2 s before the vessel ended.

**VES-3.** A part that strikes the ground or another vessel faster than its crash tolerance is destroyed, and shields the rest only a little: it takes no more out of the vessel's motion than its own mass moving at its crash tolerance has. What is left of the vessel keeps the rest of its speed, falls on, and strikes in its turn, each part judged by its own tolerance. So a crumpling engine and tank save the pod above them from a landing somewhat too hard, and nothing does from a fall at many times what its parts can take. At a speed below the tolerance of all that strikes, nothing gives way.

**VES-4.** When a crash ends the flight (VES-1), its wreckage does not stop dead: every part of a vessel that is on the ground or in the water and cannot be controlled, and that moves over the ground faster than its crash tolerance at that moment, is destroyed, and the kerbals in it die (CREW-5). What stands, floats or moves slower is left where it is. A player who leaves the flight destroys nothing by it.

## 2. Joint stress

**VES-2.** How hard each joint is working is known to the player while it is loaded: its load as a share of the load that breaks it (VES-1), as two figures, force (tension or shear) and torque (bending or torsion), smoothed over a tenth of a second so that a single jolt does not flash. A joint is shown from a tenth of its strength; below that it is not. Compression is not counted, since it never breaks a joint.

