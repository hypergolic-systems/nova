# Vessels

What a vessel is, how vessels come into being and end, and which vessel the player flies. How rules are written and kept: [`README.md`](README.md). A vessel separated by staging a decoupler is in [`staging.md`](staging.md) (STAGE-9 to STAGE-14).

## 1. Break-up

**VES-1.** A vessel that physics breaks apart (a joint failing under its load, parts destroyed in a crash) becomes the pieces it broke into, each a vessel of its own. The piece that holds the vessel's root part stays the vessel; every other piece is a new vessel. If the root part itself is destroyed, every piece is a new vessel and the vessel ends. If the vessel being flown ends in a break-up, the game chooses what the player flies next: a piece of that break-up that can be controlled (the most massive); otherwise the nearest controllable, stable vessel; otherwise the flight ends at the tracking station. Wreckage that cannot be controlled is never flown. A piece of "that break-up" is one split off in the 2 s before the vessel ended.
